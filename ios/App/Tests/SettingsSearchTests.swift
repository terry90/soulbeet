import Foundation
import Testing

@testable import Soulbeet

struct SettingsSearchTests {
    private func found(_ words: String) -> [SettingsHit] { settingsFound(by: words) }

    @Test(arguments: ["", "  "]) func withoutWordsThereAreTheFirstPages(words: String) {
        #expect(found(words) == SettingsPage.first.map { SettingsHit(page: $0) })
        #expect(!SettingsPage.first.contains(.downloads))
    }

    @Test(arguments: [
        ("quality", SettingsPage.general, "Wi-Fi Quality"), (" THEME ", .general, "Theme"), ("offline", .library, "Offline Only"),
        ("concurrent", .downloads, "Concurrent Downloads"), ("sign out", .account, "Sign Out"), ("songs to", .advanced, "Songs to Add"),
        ("licen", .about, "License"),
    ])
    func findsThePageOfASetting(words: String, page: SettingsPage, setting: String) {
        #expect(found(words) == [SettingsHit(page: page, setting: setting)])
    }

    /// Words people know from other apps.
    @Test(arguments: [("replaygain", SettingsPage.general), ("scrobble", .advanced), ("log out", .account)])
    func knowsOtherNames(words: String, page: SettingsPage) { #expect(found(words) == [SettingsHit(page: page)]) }

    @Test func findsAPageByItsName() { #expect(found("discovery").contains { $0.page == .discovery }) }

    /// The page that holds a setting comes before the one that leads there.
    @Test func theInnerPageComesFirst() {
        #expect(found("downloads").map(\.page) == [.downloads, .library])
    }

    @Test func findsNothing() { #expect(found("xylophone") == []) }

    /// Otherwise a search would lead to a page without the setting.
    @Test func everySettingIsInThePages() throws {
        let screens = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "../Sources/Screens")
        let source = try ["SettingsPages", "EndlessRow", "MixSettingsScreen"]
            .map { try String(contentsOf: screens.appending(path: "\($0).swift"), encoding: .utf8) }.joined()
        for page in SettingsPage.allCases {
            #expect(!page.settings.isEmpty)
            for setting in page.settings { #expect(source.contains("\"\(setting)\""), "\(setting)") }
        }
    }
}
