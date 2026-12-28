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

[![Latest release](https://img.shields.io/github/v/release/RizwanAhsan99/Soulbeet-iOS)](https://github.com/RizwanAhsan99/Soulbeet-iOS/releases/latest)
[![Tests](https://img.shields.io/github/actions/workflow/status/RizwanAhsan99/Soulbeet-iOS/main.yml?branch=main&label=tests)](https://github.com/RizwanAhsan99/Soulbeet-iOS/actions/workflows/main.yml)
![iOS 18 or later](https://img.shields.io/badge/iOS-18%2B-blue)
[![License](https://img.shields.io/github/license/RizwanAhsan99/Soulbeet-iOS)](LICENSE)
[![Stars](https://img.shields.io/github/stars/RizwanAhsan99/Soulbeet-iOS)](https://github.com/RizwanAhsan99/Soulbeet-iOS)

## Install

You need

- an iPhone with iOS 18 or later,
- a running [Soulbeet server](https://github.com/terry90/soulbeet#quick-start) (the app is built for version 1.0.0) and an account on it that is linked to Navidrome,
- an app that signs and installs `.ipa` files, such as [SideStore](https://sidestore.io). The app is not in the App Store.

1. **Add the source** to SideStore. New versions then show up there by themselves.
   ```text
   https://raw.githubusercontent.com/RizwanAhsan99/Soulbeet-iOS/source/apps.json
   ```
   This was tested on SideStore. Other apps that read AltStore sources should work too. You can also download the `.ipa` from the [latest release](https://github.com/RizwanAhsan99/Soulbeet-iOS/releases/latest) and open it in SideStore.

2. **Install Soulbeet.** Apps signed with a free Apple account stop opening after 7 days, until SideStore signs them again.

3. **Sign in.** Enter the address of your server and sign in with your password or your server's single sign-on. Or open **Settings > Account > Link a Device** on the Soulbeet website and scan the QR code.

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

You need a Mac with Apple silicon, Xcode 27 and [Homebrew](https://brew.sh).

1. **Get the code**, with Soulbeet's core:
   ```bash
   git clone --recurse-submodules https://github.com/RizwanAhsan99/Soulbeet-iOS.git
   cd Soulbeet-iOS
   ```

2. **Install the tools**:
   ```bash
   brew install rustup xcodegen
   export PATH="$(brew --prefix)/opt/rustup/bin:$PATH"
   rustup toolchain install 1.91 --profile minimal
   rustup target add --toolchain 1.91 aarch64-apple-ios aarch64-apple-ios-sim
   ```

3. **Build the core**. The first time takes several minutes.
   ```bash
   scripts/build-core.sh
   ```

4. **Build the app**:
   - For an unsigned `.ipa` in `build/`, run `scripts/build-ipa.sh 1`.
   - For Xcode, write `DEVELOPMENT_TEAM = <your Apple team ID>` into `App/Local.xcconfig`, run `xcodegen` in `App` and open `App/Soulbeet.xcodeproj`.

Run the tests with `scripts/test.sh`. They need a simulator named iPhone 17.

| Folder | What is in it |
| :--- | :--- |
| `App/Sources` | The app, in SwiftUI |
| `App/Tests` | Its tests |
| `SoulbeetCore` | The Swift package around Soulbeet's shared Rust core |
| `vendor/soulbeet` | Soulbeet itself, unchanged |
| `scripts` | Building, testing and releasing |

## Credits and license

Built on [Soulbeet](https://github.com/terry90/soulbeet) by Terry Raimondo. The core, the logo, the colors and the sample covers in the screenshots come from there. This is a separate project, so please report problems with the iPhone app [here](https://github.com/RizwanAhsan99/Soulbeet-iOS/issues).

[MIT License](LICENSE). See [NOTICE](NOTICE) for Soulbeet, the icons and the fonts.
