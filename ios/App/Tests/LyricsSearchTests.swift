import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct LyricsSearchTests {
    private let connection = Connection()

    private nonisolated static func entry(_ id: Int, _ words: String, seconds: Double? = 200) -> String {
        #"{"id":\#(id),"trackName":"T","artistName":"A","duration":\#(seconds.map { "\($0)" } ?? "null"),"plainLyrics":"\#(words)"}"#
    }

    private func search(
        title: String = "Tide", artist: String = "Ann", _ answer: @escaping @Sendable (String) -> String
    ) -> (StubServer, LyricsSearch) {
        let server = StubServer { .init(body: answer($0.url.query(percentEncoded: false) ?? "")) }
        var song = FfiTrack.fake("a", seconds: 200)
        (song.title, song.artistName) = (title, artist)
        return (server, LyricsSearch(song: song, server: Lrclib(server: server.url, configuration: StubServer.configuration), connection: connection))
    }

    private func ids(_ search: LyricsSearch) -> [Int]? {
        if case .found(let list) = search.state { list.map(\.id) } else { nil }
    }

    @Test(arguments: [
        ("Tide (feat. Ann)", "Tide"), ("Tide [ft. Ann & Ben]", "Tide"), ("Tide (with Ann) - Live", "Tide - Live"),
        ("Tide feat. Ann", "Tide"), ("Tide (Featuring Ann) (Live)", "Tide (Live)"), ("Tide (Live)", "Tide (Live)"),
        ("With You", "With You"), ("Within (Without)", "Within (Without)"), ("(feat. Ann)", "(feat. Ann)"),
    ])
    func leavesGuestsOut(title: String, short: String) { #expect(searchTitle(title) == short) }

    @Test(arguments: [
        ("Ann, Ben", "Ann"), ("Ann • Ben", "Ann"), ("Ann & Ben", "Ann"), ("Ann feat. Ben", "Ann"), ("Ann", nil), ("Andy Sandx", nil),
    ])
    func findsTheFirstArtist(artists: String, first: String?) { #expect(firstArtist(of: artists) == first) }

    @Test func theClosestLengthComesFirst() async {
        let (_, search) = search { _ in
            "[" + [
                Self.entry(1, "one", seconds: 230), Self.entry(2, "two", seconds: nil), Self.entry(3, "three", seconds: 201.2),
                Self.entry(4, "[00:01.00]four", seconds: 198.8), Self.entry(5, "three", seconds: 260),
            ].joined(separator: ",") + "]"
        }
        await search.search()
        #expect(ids(search) == [4, 3, 1, 2])
    }

    @Test func severalArtistsGetASecondChance() async {
        let (server, search) = search(artist: "Ann, Ben") { $0.contains("Ben") ? "[]" : "[\(Self.entry(1, "one"))]" }
        await search.search()
        #expect(ids(search) == [1] && server.requests.count == 2)
    }

    @Test func tellsWhenThereIsNothing() async {
        let (server, search) = search { _ in "[]" }
        await search.search()
        #expect(search.state == .nothing && server.requests.count == 1)
    }

    @Test func anOldAnswerIsDropped() async {
        let (server, search) = search { $0.contains("New") ? "[\(Self.entry(2, "new"))]" : "[\(Self.entry(1, "old"))]" }
        let old = Task { await search.search() }
        while server.requests.isEmpty { await Task.yield() }
        search.title = "New"
        await search.search()
        await old.value
        #expect(ids(search) == [2])
    }

    @Test func asksNobodyWithoutWordsOrOffline() async {
        let (server, search) = search { _ in "[]" }
        search.title = "  "
        await search.search()
        #expect(search.state == .idle)
        search.title = "Tide"
        connection.settings.isOfflineOnly = true
        await search.search()
        #expect(search.state == .failed("Go online to search LRCLIB.") && server.requests.isEmpty)
    }

    @Test func aBrokenAnswerIsNotNothing() async {
        let (_, search) = search { _ in "<html></html>" }
        await search.search()
        #expect(search.state == .failed("LRCLIB could not be reached. Try again later."))
    }
}
