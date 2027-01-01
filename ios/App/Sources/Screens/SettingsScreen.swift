import SwiftUI

/// The pages of Settings. Android has the same ones, except About.
enum SettingsPage: CaseIterable {
    case general, library, discovery, account, advanced, about
    /// Inside another one. Only a search leads straight to it.
    case downloads, volume, queue, taste, history, password, link

    static let first = allCases.filter { $0.outer == nil }

    /// The page that leads here.
    private var outer: SettingsPage? {
        switch self {
        case .downloads: .library
        case .volume, .queue: .advanced
        case .taste, .history: .discovery
        case .password, .link: .account
        default: nil
        }
    }

    var title: String {
        switch self {
        case .general: SettingsWord.general.text
        case .library: SettingsWord.library.text
        case .discovery: SettingsWord.discovery.text
        case .account: SettingsWord.account.text
        case .advanced: SettingsWord.advanced.text
        case .about: SettingsWord.about.text
        case .downloads: SettingsWord.downloads.text
        case .volume: SettingsWord.volume.text
        case .queue: SettingsWord.queue.text
        case .taste: SettingsWord.taste.text
        case .history: SettingsWord.history.text
        case .password: SettingsWord.changePassword.text
        case .link: SettingsWord.linkDevice.text
        }
    }

    /// What is inside. For a page inside another one, where it is.
    var summary: String {
        switch self {
        case .general: SettingsWord.aboutGeneral.text
        case .library: SettingsWord.aboutLibrary.text
        case .discovery: SettingsWord.aboutDiscovery.text
        case .account: SettingsWord.aboutAccount.text
        case .advanced: SettingsWord.aboutAdvanced.text
        case .about: SettingsWord.aboutAbout.text
        case .downloads, .volume, .queue, .taste, .history, .password, .link: outer?.title ?? ""
        }
    }

    /// The names of the settings on it, as the page shows them.
    var settings: [SettingsWord] {
        switch self {
        case .general: [.keepVolume, .keepPlaying, .variety, .language] + (Look.supportsGlass ? [.look] : []) + [.theme, .alerts]
        case .library:
            [.offlineOnly, .receiveShares, .shareHistory, .oneStar, .lyrics, .wordTiming, .refreshLibrary, .lastSynced, .pendingChanges]
        case .discovery:
            [.mixes, .seasonal, .skipLive, .songCount, .playlistName, .reviewDays, .comfortZone, .freshPicks, .deepCuts]
        case .account: [.user, .server, .disconnect]
        case .advanced: [.changedOnly, .followDevices]
        case .about: [.version, .privacyPolicy, .license]
        case .downloads:
            [
                .limit, .concurrentDownloads, .playbackQuality, .wifi, .mobileData, .automaticDownloads, .favorites, .driveMix,
                .weeklyRadar, .seasonalMixes,
            ]
        case .volume: [.volumeMethod, .adjustment]
        case .queue: [.songsToAdd, .addWhenLeft, .previews]
        case .taste: [.homeCountry, .weatherCity, .liveLocation, .localBalance]
        case .history: [.previews]
        case .password: [.currentPassword, .newPassword, .confirmPassword]
        case .link: [.newCode]
        }
    }

    /// Other names people may look for.
    fileprivate var otherNames: [String] {
        switch self {
        case .general: ["Notifications"]
        case .volume: ["ReplayGain"]
        case .queue: ["Endless"]
        case .account: ["Log Out", "Sign Out"]
        case .link: ["QR Code", "Pair"]
        case .history: ["Count Plays", "Scrobble"]
        default: []
        }
    }

    var icon: String {
        switch self {
        case .general: "slider.horizontal.3"
        case .library: "music.note.list"
        case .discovery: "safari"
        case .account: "person.crop.circle"
        case .advanced: "gearshape"
        case .about: "info.circle"
        case .downloads: "arrow.down.circle"
        case .volume: "speaker.wave.2"
        case .queue: "text.line.first.and.arrowtriangle.forward"
        case .taste: "cloud.sun"
        case .history: "clock.arrow.circlepath"
        case .password: "key"
        case .link: "qrcode"
        }
    }
}

/// A page that a search found, with the setting that fits the words.
struct SettingsHit: Equatable {
    let page: SettingsPage
    var setting: String?
}

/// Without words, the first pages. Otherwise a page that leads to another one comes after it. What is not there now is left out.
func settingsFound(by words: String, without: Set<SettingsWord> = [], withoutPages: Set<SettingsPage> = []) -> [SettingsHit] {
    guard let words = words.unlessBlank else { return SettingsPage.first.map { SettingsHit(page: $0) } }
    let fits = { (name: String) in name.localizedStandardContains(words) }
    return SettingsPage.allCases.reversed().filter { !withoutPages.contains($0) }.compactMap { page in
        if let setting = page.settings.filter({ !without.contains($0) }).map(\.text).first(where: fits) { return SettingsHit(page: page, setting: setting) }
        return fits(page.title) || SettingsPage.first.contains(page) && fits(page.summary) || page.otherNames.contains(where: fits) ? SettingsHit(page: page) : nil
    }
}

struct SettingsScreen: View {
    let account: Account
    @State var words = ""
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isTyping: Bool

    var body: some View {
        NavigationStack {
            CardList {
                let hits = services.settingsFound(by: words)
                ForEach(hits, id: \.page) { hit in
                    Section {
                        NavigationLink(value: hit.page) { SettingsRow(page: hit.page, detail: detail(of: hit)) }
                    }
                }
                if hits.isEmpty {
                    Text(SettingsWord.nothingFound.text).role(.body).foregroundStyle(Palette.textSecondary)
                        .listRowBackground(Color.clear)
                }
            }
            .listSectionSpacing(10)
            // The field has its own room below.
            .contentMargins(.top, 2, for: .scrollContent)
            .scrollDismissesKeyboard(.immediately)
            .pinnedAtTop {
                let search = SettingsWord.search.text
                SearchField(title: search, prompt: search, clear: SettingsWord.clearSearch.text, words: $words, isTyping: $isTyping)
            }
            .pageTop(SettingsWord.settings.text, .sheet) { Button(SettingsWord.done.text) { dismiss() } }
            .navigationDestination(for: SettingsPage.self) { page in
                switch page {
                case .general: GeneralSettings()
                case .library: LibrarySettings()
                case .discovery: DiscoverySettings()
                case .account: AccountSettings(account: account)
                case .advanced: AdvancedSettings()
                case .about: AboutPage()
                case .downloads: DownloadSettings()
                case .volume: VolumeSettings()
                case .queue: QueueSettings()
                case .taste: TasteSettingsPage()
                case .history: HistorySettings()
                case .password: PasswordScreen()
                case .link: LinkDeviceScreen(username: account.username)
                }
            }
        }
        .task(id: words.isEmpty) { if !words.isEmpty, services.connection.isOnline { await services.loadForSearch() } }
    }
}

extension AppServices {
    /// Without the settings that the server or the phone does not offer now.
    func settingsFound(by words: String) -> [SettingsHit] {
        var pages: Set<SettingsPage> = connection.settings.isOfflineOnly ? [.password] : []
        if !advancedPages(changedOnly: false).contains(.history) { pages.insert(.history) }
        return Soulbeet.settingsFound(
            by: words, without: libraryPreferences.isOn(.wordTiming) == nil ? [.lyrics, .wordTiming] : [], withoutPages: pages)
    }

    /// Asks what the server offers.
    func loadForSearch() async {
        async let preferences: Void = libraryPreferences.load()
        async let plays: Void = discoveryPlays.load()
        _ = await (preferences, plays)
    }
}

extension SettingsScreen {
    /// Downloads that stopped matter more than what is inside.
    private func detail(of hit: SettingsHit) -> String {
        if hit.page == .library, services.downloads.pause == .limitReached { return SettingsWord.limitReached.text }
        return hit.setting ?? hit.page.summary
    }
}

struct SettingsRow: View {
    let page: SettingsPage
    let detail: String
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        HStack(spacing: 14) {
            // Large text needs the room.
            if !size.isAccessibilitySize {
                Image(systemName: page.icon).font(.system(size: 20)).foregroundStyle(Palette.textSecondary).frame(width: 28)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(page.title).role(.body).foregroundStyle(Palette.text)
                Text(detail).role(.small).foregroundStyle(Palette.textSecondary)
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
}
