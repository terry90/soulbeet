import Foundation
import Testing

@testable import Soulbeet

@MainActor
final class ListChoicesTests {
    private let name = "ListChoicesTests-\(UUID().uuidString)"
    private let defaults: UserDefaults
    private var account: Account?

    init() throws {
        defaults = try #require(UserDefaults(suiteName: name))
        account = try Self.account("u1")
    }

    isolated deinit { defaults.removePersistentDomain(forName: name) }

    private static func account(_ user: String, server: String = "https://example.com") throws -> Account {
        Account(server: try #require(URL(string: server)), userID: user, username: "alice")
    }

    private func choices() -> ListChoices { ListChoices(defaults: defaults) { [weak self] in self?.account } }
    private func playlist(_ id: String) -> SortedList { .playlist(id: id, isMix: false) }

    @Test func everyListHasItsOwn() {
        let choices = choices()
        choices.choose(.title, for: playlist("p"))
        choices.choose(.artist, for: .favorites)
        #expect(choices.order(of: playlist("p")) == ListOrder(key: .title))
        #expect(choices.order(of: .favorites) == ListOrder(key: .artist))
        #expect(choices.order(of: playlist("q")) == ListOrder(key: .recentlyAdded))
        #expect(choices.order(of: .playlist(id: "m", isMix: true)) == ListOrder(key: .custom))
        #expect(choices.order(of: .songs) == ListOrder(key: .title))
        #expect(choices.order(of: .downloaded) == ListOrder(key: .recentlyDownloaded))
        // A page has to read a mix again when its first choice is the default of a playlist.
        #expect(choices.chosen(for: .playlist(id: "m", isMix: true)) == nil)
        choices.choose(.recentlyAdded, for: .playlist(id: "m", isMix: true))
        #expect(choices.chosen(for: .playlist(id: "m", isMix: false)) == ListOrder(key: .recentlyAdded))
    }

    @Test func theSameAgainReverses() {
        let choices = choices()
        choices.choose(.title, for: .songs)
        #expect(choices.order(of: .songs) == ListOrder(key: .title, isReversed: true))
        choices.choose(.title, for: .songs)
        #expect(choices.order(of: .songs) == ListOrder(key: .title))
        choices.choose(.title, for: .songs)
        choices.choose(.artist, for: .songs)
        #expect(choices.order(of: .songs) == ListOrder(key: .artist))
    }

    @Test func staysAfterARestart() {
        let first = choices()
        first.choose(.year, for: .downloaded)
        first.choose(.year, for: .downloaded)
        first.choose(.album, for: playlist("p"))
        first.setPinned(true, playlist: "p")
        let next = choices()
        #expect(next.order(of: .downloaded) == ListOrder(key: .year, isReversed: true))
        #expect(next.order(of: playlist("p")) == ListOrder(key: .album) && next.pinnedPlaylists == ["p"])
    }

    @Test func anotherAccountSeesNothing() throws {
        let choices = choices()
        choices.choose(.album, for: .songs)
        choices.setPinned(true, playlist: "p")
        let first = account
        for other in [try Self.account("u2"), try Self.account("u1", server: "https://other.example.com"), nil] {
            account = other
            #expect(choices.order(of: .songs) == ListOrder(key: .title) && choices.pinnedPlaylists.isEmpty)
        }
        choices.setPinned(true, playlist: "q")
        account = first
        #expect(choices.order(of: .songs) == ListOrder(key: .album) && choices.pinnedPlaylists == ["p"])
    }

    @Test func newestPinFirst() {
        let choices = choices()
        for id in ["a", "b", "c", "a"] { choices.setPinned(true, playlist: id) }
        #expect(choices.pinnedPlaylists == ["c", "b", "a"])
        choices.setPinned(false, playlist: "b")
        choices.setPinned(false, playlist: "never")
        #expect(choices.pinnedPlaylists == ["c", "a"])
    }

    @Test func remembersTheOrderOfPins() {
        let choices = choices()
        for id in ["d", "gone", "b", "a"] { choices.setPinned(true, playlist: id) }
        // "gone" is not on the page now. It keeps its place for when it comes back.
        choices.arrangePins(["d", "a", "b"])
        #expect(choices.pinnedPlaylists == ["d", "a", "gone", "b"])
        #expect(self.choices().pinnedPlaylists == ["d", "a", "gone", "b"])
        // Another device may have deleted one while it was dragged.
        choices.arrangePins(["b", "never", "a"])
        #expect(choices.pinnedPlaylists == ["d", "b", "gone", "a"])
        choices.setPinned(true, playlist: "new")
        #expect(choices.pinnedPlaylists.first == "new")
    }

    @Test(arguments: [("Title", SortKey.title), ("Artist", .artist), ("Recently Added", .recentlyAdded), ("Else", .title)])
    func takesOverTheOldSongOrder(old: String, key: SortKey) {
        defaults.set(old, forKey: "songOrder")
        let choices = choices()
        #expect(choices.order(of: .songs) == ListOrder(key: key))
        #expect(choices.order(of: .favorites) == ListOrder(key: .recentlyAdded))
        choices.choose(.album, for: .songs)
        #expect(choices.order(of: .songs) == ListOrder(key: .album))
    }

    @Test func ignoresDamagedSettings() throws {
        defaults.set(Data("no".utf8), forKey: "listChoices")
        #expect(choices().order(of: .songs) == ListOrder(key: .title))
        // From another version: an unknown option, and one that this list does not have.
        let first = choices()
        first.setPinned(true, playlist: "p")
        let data = try #require(defaults.data(forKey: "listChoices"))
        let text = try #require(String(data: data, encoding: .utf8))
        #expect(text.contains(#""orders":{}"#))
        let changed = text.replacingOccurrences(of: #""orders":{}"#, with: #""orders":{"songs":"mood","favorites":"year"}"#)
        defaults.set(Data(changed.utf8), forKey: "listChoices")
        let next = choices()
        #expect(next.order(of: .songs) == ListOrder(key: .title) && next.order(of: .favorites) == ListOrder(key: .recentlyAdded))
        #expect(next.pinnedPlaylists == ["p"])
    }
}
