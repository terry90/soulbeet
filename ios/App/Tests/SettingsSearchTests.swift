import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct SettingsSearchTests {
    private func found(_ words: String) -> [SettingsHit] { settingsFound(by: words) }

    @Test(arguments: ["", "  "]) func withoutWordsThereAreTheFirstPages(words: String) {
        #expect(found(words) == SettingsPage.first.map { SettingsHit(page: $0) })
        #expect(SettingsPage.allCases.filter { !SettingsPage.first.contains($0) } == [.downloads, .volume, .queue, .taste, .history, .password, .link])
    }

    @Test(arguments: [
        ("quality", SettingsPage.downloads, "Playback quality"), (" THEME ", .general, "Theme"), ("offline", .library, "Offline only"),
        ("concurrent", .downloads, "Concurrent downloads"), ("confirm", .password, "Confirm new password"), ("new code", .link, "Generate new code"), ("disconnect", .account, "Disconnect from server"), ("songs to", .queue, "Songs to add"),
        ("method", .volume, "Volume method"), ("changed", .advanced, "Show changed settings"), ("follow", .advanced, "Follow other devices"),
        ("licen", .about, "License"), ("privacy", .about, "Privacy policy"), ("receive", .library, "Receive shared music"), ("word t", .library, "Look up word timing"),
        ("limit", .downloads, "Music storage limit"), ("favorites", .downloads, "Favorites"), ("radar", .downloads, "Weekly Radar"),
        ("skip live", .discovery, "Skip live recordings"), ("discovery mix", .discovery, "Discovery mixes"),
        ("city", .taste, "Weather City (optional)"), ("live a", .taste, "Live Approximate Location"), ("balance", .taste, "Local Music Balance"), ("country", .taste, "Home Country"),
        ("one star", .library, "Delete library songs I rate one star"), ("lyrics", .library, "Lyrics"),
        ("number of", .discovery, "Number of songs"), ("playlist n", .discovery, "Playlist name"), ("days to", .discovery, "Days to review"),
        ("comfort", .discovery, "Comfort Zone"), ("fresh p", .discovery, "Fresh Picks"), ("deep c", .discovery, "Deep Cuts"),
    ])
    func findsThePageOfASetting(words: String, page: SettingsPage, setting: String) {
        #expect(found(words) == [SettingsHit(page: page, setting: setting)])
    }

    /// Words people know from other apps.
    @Test(arguments: [("replaygain", SettingsPage.volume), ("endless", .queue), ("scrobble", .history), ("count plays", .history), ("qr", .link), ("log out", .account), ("sign out", .account)])
    func knowsOtherNames(words: String, page: SettingsPage) { #expect(found(words) == [SettingsHit(page: page)]) }

    @Test func findsAPageByItsName() { #expect(found("discovery").contains { $0.page == .discovery }) }

    /// The page that holds a setting comes before the one that leads there.
    @Test func theInnerPageComesFirst() {
        #expect(found("downloads").map(\.page) == [.downloads, .library])
        #expect(found("previews").map(\.page) == [.history, .queue])
        #expect(found("listening h").map(\.page) == [.history])
        #expect(found("volume").map(\.page) == [.volume, .advanced, .general])
    }

    @Test func thePrivacyPolicyIsInTheRepository() throws {
        let path = try #require(AboutPage.privacyPolicy.path().split(separator: "/blob/master/").last)
        let repository = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "../../..")
        #expect(FileManager.default.fileExists(atPath: repository.appending(path: path).standardizedFileURL.path()))
    }

    /// What the server or the phone does not offer now is not on the pages either.
    @Test func leavesOutWhatIsNotThere() {
        #expect(settingsFound(by: "timing", without: [.wordTiming]) == [] && settingsFound(by: "lyrics", without: [.wordTiming, .lyrics]) == [])
        #expect(settingsFound(by: "scrobble", withoutPages: [.history]) == [])
        #expect(settingsFound(by: "", withoutPages: [.history]).count == SettingsPage.first.count)
    }

    @MainActor @Test func knowsWhatIsNotThere() async throws {
        let stage = try await Stage { $0.preferences?.lrclibWordTiming = nil }
        let services = stage.services
        await services.loadForSearch()
        #expect(services.settingsFound(by: "timing") == [] && services.settingsFound(by: "lyrics") == [])
        #expect(services.settingsFound(by: "scrobble") == [])
        #expect(services.settingsFound(by: "confirm").map(\.page) == [.password])
        services.connection.settings.isOfflineOnly = true
        #expect(services.settingsFound(by: "confirm") == [])
        services.connection.settings.isOfflineOnly = false
        stage.core.answers.preferences?.lrclibWordTiming = false
        stage.core.answers.history = FfiDiscoveryHistory(server: "", userId: "u1", sessionId: "s", enabled: false, generation: 1)
        await services.loadForSearch()
        #expect(services.settingsFound(by: "timing").map(\.page) == [.library] && services.settingsFound(by: "scrobble").map(\.page) == [.history])
    }

    @Test func findsNothing() { #expect(found("xylophone") == []) }

    /// Otherwise a search would lead to a page without the setting.
    @Test func everySettingIsInThePages() throws {
        let screens = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "../Sources/Screens")
        let source = try ["SettingsPages", "AccountSettings", "AdvancedSettings", "PasswordScreen", "LinkDeviceScreen", "GeneralSettings", "LibrarySettings", "MixSettingsScreen", "TasteSettingsScreen", "../Discovery/MixSettings"]
            .map { try String(contentsOf: screens.appending(path: "\($0).swift"), encoding: .utf8) }.joined()
        for page in SettingsPage.allCases {
            #expect(!page.settings.isEmpty)
            for setting in page.settings {
                // Two can have the same text.
                let words = SettingsWord.allCases.filter { $0.text == setting.text }.map { "SettingsWord.\($0).text" }
                #expect(words.contains { source.contains($0) }, "\(setting)")
            }
        }
    }
}
