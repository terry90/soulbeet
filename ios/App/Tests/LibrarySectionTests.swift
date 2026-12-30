import SwiftUI
import Testing

@testable import Soulbeet

@MainActor
struct LibrarySectionTests {
    @Test func sectionsStandInOrder() {
        #expect(LibrarySection.allCases.map(\.title) == ["Playlists", "Songs", "Albums", "Artists", "Favorites", "Discovery", "Downloaded", "Care", "Stats"])
    }

    @Test func opensTheLastSection() throws {
        let name = "LibrarySectionTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let section = AppStorage(wrappedValue: LibrarySection.playlists, LibrarySection.key, store: defaults)
        #expect(section.wrappedValue == .playlists)
        defaults.set("albums", forKey: LibrarySection.key)
        #expect(section.wrappedValue == .albums)
        // From another version.
        defaults.set("genres", forKey: LibrarySection.key)
        #expect(section.wrappedValue == .playlists)
    }

    @Test func tellsHowLongAListIs() {
        #expect(listLength(count: 1, seconds: 59) == "1 song · 1 min")
        #expect(listLength(count: 12, seconds: 2_880) == "12 songs · 48 min")
        #expect(listLength(count: 40, seconds: 9_000) == "40 songs · 2 hr 30 min")
        #expect(listLength(count: 3, seconds: 0) == "3 songs")
    }
}
