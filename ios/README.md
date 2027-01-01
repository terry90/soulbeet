# Soulbeet for iPhone

**Your own music server, at home on your iPhone.**

A native iPhone app for [Soulbeet](https://github.com/terry90/soulbeet), the self-hosted music player powered by Navidrome and beets. Play your library, keep songs for when you are offline, find new music and send it to your speakers.

[Install](#install) · [Screenshots](#screenshots) · [Features](#features) · [Build from source](#build-from-source) · [Privacy](PRIVACY.md)

<p align="center">
  <a href="screenshots/home-glass.jpg"><img src="screenshots/home-glass.jpg" alt="Home in Liquid Glass" width="300" /></a>
  <a href="screenshots/home-classic.jpg"><img src="screenshots/home-classic.jpg" alt="Home in Classic" width="300" /></a>
  <br />
  <sub>Home in Liquid Glass and in Classic</sub>
</p>

On iOS 26 and later you choose between two looks: **Liquid Glass**, made for the newest iPhones, and **Classic**, which looks like Soulbeet on Android. iOS 18 always shows Classic. Each look comes in two themes: **Midnight**, a dark purple, and **Pure Black**.

## Install

You need an iPhone with iOS 18 or later and an account on a [Soulbeet server](../README.md#quick-start) linked to Navidrome.

1. [Build the app](#build-from-source) and install it from Xcode, or sign and install the unsigned `.ipa` with a tool such as [SideStore](https://sidestore.io).
2. On the Soulbeet website, open **Settings > Account > Link a Device**. In the app, tap **Scan QR Code**, or tap **Enter Pairing Code** and type the code. To sign in with your password or single sign-on instead, enter your server address and tap **Continue**.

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
- **Discover**: Daily Mixes, moments and seasonal mixes. Go through new picks and keep or drop them, there or in **Library > Discovery**, choose which mixes you get and how many songs they bring, match them to your home country and the weather, or play a mood by style, era and more.
- **Endless and radio**: similar songs go on when your queue runs low, as familiar or adventurous as you like. Start a radio from any song or artist.
- **Search**: your library and the music catalog in one place. Request songs and albums for your server, choose the source yourself, or switch to **Sources** and search your download services by text. Pick the edition of an album you want. Hear 30 seconds of a song you do not have yet, when your server offers previews.
- **Activity**: follow downloads to your iPhone, transfers on the server, imports, upgrades and history. Import music files that are on your server or a playlist from a link, and retry or remove what failed. Pick the right release when a download needs a match.
- **Speakers and devices**: play over AirPlay, Bluetooth and Google Cast. While the app is open, the iPhone's volume buttons control the Cast speaker. Move the music to another phone, computer or TV that runs Soulbeet, or control what plays there, if you like automatically.
- **Player**: the audio quality you are hearing, lyrics that follow the song, also as a single line below the cover, with a search in LRCLIB for songs whose lyrics are missing or not synced, a queue you can rearrange, clear and save as a playlist, and controls on the Lock Screen, in the Dynamic Island and in Control Center, also for music on a Cast speaker or another device. Choose the quality for Wi-Fi and for mobile data, and balance the volume between songs.
- **Sharing**: see music that others on your server share with you.
- **Accessibility**: made for large text and VoiceOver.

Server settings stay on the Soulbeet website. So does choosing a match for music you import from a folder.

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

Choose the **Soulbeet** scheme and an iPhone simulator. To run on your phone, select it in Xcode and put your own values in the ignored file `ios/App/Local.xcconfig`.

```xcconfig
DEVELOPMENT_TEAM = YOUR_TEAM_ID
SOULBEET_BUNDLE_ID = com.example.soulbeet
```

- Run `ios/scripts/build-core.sh` again after changes to the Rust core or its dependencies. It builds [client-core](../lib/client-core) for the device and simulator and generates the Swift bindings in [SoulbeetCore](SoulbeetCore).
- Run `ios/scripts/test.sh` for the simulator suite. It defaults to **iPhone 17**. To select a different simulator, use its name, for example `ios/scripts/test.sh all "iPhone 16"`. Replace `all` with `logic`, `pages` or `sheets` to run a single group.
- Run `ios/scripts/build-ipa.sh 1` to produce an unsigned IPA and Xcode archive in `ios/build/`. The argument is the build number. Both scripts regenerate the Xcode project from [project.yml](App/project.yml).

## Distribution

The [iPhone workflow](../.github/workflows/ios.yml) builds on a GitHub-hosted Mac. By default it runs the simulator suite and makes an unsigned archive. Pull requests and server releases never upload a build to Apple.

### Set up signing

1. In the organization's [Apple Developer account](https://developer.apple.com/account/), register the explicit App ID `fr.insynia.soulbeet`. Create the corresponding iOS app in [App Store Connect](https://appstoreconnect.apple.com/). Confirm the identifier before the first upload. The original standalone app has a different identifier, so its downloads and sign-in stay in that installation.
2. Create an [App Store Connect team API key](https://developer.apple.com/help/app-store-connect/get-started/app-store-connect-api/) with access to cloud signing and uploads. Store the downloaded key securely. Xcode uses [cloud-managed signing](https://developer.apple.com/help/account/certificates/cloud-managed-certificates/).
3. Use a GitHub environment named `app-store-connect` restricted to the `master` branch, with a required reviewer and administrator bypass disabled. Add the following **environment secrets**. Keep signing credentials out of repository secrets, project files and logs.

   | Secret | Value |
   | --- | --- |
   | `APPLE_TEAM_ID` | Team ID from Apple Developer membership details |
   | `ASC_ISSUER_ID` | Issuer ID from App Store Connect |
   | `ASC_KEY_ID` | Team key ID |
   | `ASC_PRIVATE_KEY` | Complete contents of the downloaded `.p8` file, including line breaks |

### Betas and stable releases

1. Run **Actions > iPhone > Run workflow** on `master` and select **Send this master build to App Store Connect after approval**. Check the commit and the test results before approving the deployment. The archive is kept for one day. Only the upload job uses the key.
2. The marketing version comes from `lib/client-core/Cargo.toml` without any prerelease suffix. The workflow run number identifies the build. Start a new run for a replacement build. Rerunning the same job preserves its number.
3. For a **beta**, select the processed build in [TestFlight](https://developer.apple.com/help/app-store-connect/test-a-beta-version/testflight-overview/) and assign tester groups. Complete the export questions for the app and its linked Rust libraries. Check [Apple's requirements for France](https://developer.apple.com/help/app-store-connect/reference/app-information/export-compliance-documentation-for-encryption/) before enabling distribution there.
4. For a **stable release**, finish the [device checks](../docs/development.md#iphone-ios) and select the tested build for that version in App Store Connect. Provide current device screenshots, support and [privacy](PRIVACY.md) links, privacy disclosures, and a working review account on an isolated server with authorized demo media. [Submit for App Review](https://developer.apple.com/help/app-store-connect/manage-submissions-to-app-review/submit-an-app/) separately.

## Credits and license

Rizwan Ahsan wrote [Soulbeet for iPhone 0.6.12](https://github.com/RizwanAhsan99/Soulbeet-iOS/tree/1f083426e009d2013df8d179b21c643804dc4333). This directory includes the SwiftUI app, tests and screenshots of that version. The core, logo, colors and sample covers come from Soulbeet by Terry Raimondo.

See the [MIT license](LICENSE) and [notices](NOTICE) for Soulbeet and the icons. The app also bundles the licenses for [Space Grotesk](../web/assets/fonts/SpaceGrotesk-OFL.txt) and [Commit Mono](../web/assets/fonts/CommitMono-OFL.txt).
