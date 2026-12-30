import Foundation
import SoulbeetCore
import Synchronization
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct LyricsStoreTests {
    private static func text(_ words: String) -> String { #"[{"synced":false,"lines":[{"text":"\#(words)"}]}]"# }

    private func start() async throws -> (ServerBench, LyricsStore) {
        let bench = try await ServerBench()
        bench.replies["/api/client/lyrics"] = Self.text("Hello")
        return (bench, LyricsStore(reader: bench.reader))
    }

    private func words(_ store: LyricsStore) -> [String]? {
        if case .found(let lyrics) = store.state { lyrics.lines.map(\.text) } else { nil }
    }

    @Test func asksForTheSong() async throws {
        let (bench, store) = try await start()
        var song = FfiTrack.fake("a")
        song.title = "A & B"
        await store.show(song)
        #expect(words(store) == ["Hello"])
        let query = bench.server.requests.last?.url.query(percentEncoded: true) ?? ""
        #expect(query.contains("song_id=a") && query.contains("title=A%20%26%20B") && query.contains("artist="))
    }

    @Test func theOldSongsAnswerIsDropped() async throws {
        let (bench, store) = try await start()
        bench.replies["/api/client/lyrics"] = Self.text("Old")
        let old = Task { await store.show(.fake("a")) }
        while bench.server.requests.isEmpty { await Task.yield() }
        bench.replies["/api/client/lyrics"] = Self.text("New")
        await store.show(.fake("b"))
        await old.value
        #expect(words(store) == ["New"])
    }

    /// The player can go on while the page is closed.
    @Test func anotherSongsLyricsAreNeverShown() async throws {
        let (_, store) = try await start()
        await store.show(.fake("a"))
        #expect(store.state(of: "a") == store.state && store.state(of: "b") == .loading)
    }

    /// Without times, nothing can follow the song.
    @Test func knowsWhichSongsHaveTimes() async throws {
        let (bench, store) = try await start()
        await store.show(.fake("a"))
        #expect(words(store) == ["Hello"] && store.timed(for: "a") == nil)
        bench.replies["/api/client/lyrics"] = #"[{"synced":true,"lines":[{"start_ms":1000,"text":"One"}]}]"#
        await store.show(.fake("b"))
        #expect(store.timed(for: "b")?.lines.map(\.text) == ["One"] && store.timed(for: "a") == nil && store.timed(for: nil) == nil)
    }

    @Test func asksOnceForASong() async throws {
        let (bench, store) = try await start()
        await store.show(.fake("a"))
        bench.replies["/api/client/lyrics"] = "[]"
        await store.show(.fake("b"))
        #expect(store.state == .missing)
        await store.show(.fake("a"))
        #expect(words(store) == ["Hello"])
        await store.show(.fake("b"))
        #expect(store.state == .missing && bench.server.requests.count == 2)
    }

    @Test func tellsWhyThereIsNothing() async throws {
        let (bench, store) = try await start()
        bench.connection.settings.isOfflineOnly = true
        await store.show(.fake("a"))
        #expect(store.state == .failed("Go online to see lyrics."))
        bench.connection.settings.isOfflineOnly = false
        bench.replies.set("/api/client/lyrics", .init(status: 500))
        await store.retry()
        #expect(store.state == .failed("The server answered with error 500."))
        bench.replies["/api/client/lyrics"] = Self.text("Hello")
        await store.retry()
        #expect(words(store) == ["Hello"])
    }

    @Test func forgetsTheOldAccount() async throws {
        let (bench, store) = try await start()
        await store.show(.fake("a"))
        store.close()
        await store.show(.fake("a"))
        #expect(bench.server.requests.count == 2)
    }

    // MARK: Picked by the user

    @Test func pickedLyricsWinAndNeedNoServer() async throws {
        let bench = try await ServerBench()
        let picked = PickedLyrics()
        try picked.set("[00:01.00] low water", for: "a")
        let store = LyricsStore(reader: bench.reader, picked: picked)
        bench.connection.settings.isOfflineOnly = true
        await store.show(.fake("a"))
        #expect(words(store) == ["low water"] && store.isPicked && bench.server.requests.isEmpty)
        await store.show(.fake("b"))
        #expect(!store.isPicked)
    }

    /// The next song can start while the user still looks for lyrics.
    @Test func picksBelongToTheirSong() async throws {
        let (_, store) = try await start()
        await store.show(.fake("b"))
        try store.use("low water", for: .fake("a"))
        #expect(words(store) == ["Hello"] && !store.isPicked)
        await store.show(.fake("a"))
        #expect(words(store) == ["low water"] && store.isPicked)
    }

    @Test func aLateServerAnswerDoesNotReplaceAPick() async throws {
        let (bench, store) = try await start()
        let asking = Task { await store.show(.fake("a")) }
        while bench.server.requests.isEmpty { await Task.yield() }
        try store.use("low water", for: .fake("a"))
        await asking.value
        #expect(words(store) == ["low water"] && store.isPicked)
    }

    @Test func removingAsksTheServerAgain() async throws {
        let (bench, store) = try await start()
        bench.replies["/api/client/lyrics"] = "[]"
        await store.show(.fake("a"))
        try store.use("low water", for: .fake("a"))
        #expect(words(store) == ["low water"])
        bench.replies["/api/client/lyrics"] = Self.text("Hello")
        await store.removePicked()
        #expect(words(store) == ["Hello"] && !store.isPicked)
    }

    /// Lyrics without times can make place for some with times, and come back.
    @Test func replacesThoseOfTheServer() async throws {
        let (_, store) = try await start()
        await store.show(.fake("a"))
        #expect(words(store) == ["Hello"] && store.timed(for: "a") == nil)
        try store.use("[00:01.00] low water", for: .fake("a"))
        #expect(store.timed(for: "a")?.lines.map(\.text) == ["low water"] && store.isPicked)
        await store.show(.fake("b"))
        await store.show(.fake("a"))
        #expect(words(store) == ["low water"])
        await store.removePicked()
        #expect(words(store) == ["Hello"] && !store.isPicked)
    }

    @Test func tryingAgainAsksAgain() async throws {
        let (bench, store) = try await start()
        bench.replies["/api/client/lyrics"] = "[]"
        await store.show(.fake("a"))
        #expect(store.state == .missing)
        bench.replies["/api/client/lyrics"] = Self.text("Hello")
        await store.retry()
        #expect(words(store) == ["Hello"])
    }

    @Test func whatCannotBeSavedIsNotShown() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/client/lyrics"] = "[]"
        let nowhere = URL.temporaryDirectory.appending(path: "none-\(UUID().uuidString)/lyrics.json")
        let store = LyricsStore(reader: bench.reader, picked: PickedLyrics(file: nowhere))
        await store.show(.fake("a"))
        #expect(throws: (any Error).self) { try store.use("low water", for: .fake("a")) }
        #expect(store.state == .missing && !store.isPicked)
    }

    @Test func theNextAccountHasItsOwnPicks() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/client/lyrics"] = Self.text("Hello")
        let file = URL.temporaryDirectory.appending(path: "lyrics-\(UUID().uuidString).json")
        let store = LyricsStore(reader: bench.reader, picked: PickedLyrics(file: file))
        await store.show(.fake("a"))
        try store.use("low water", for: .fake("a"))
        store.close()
        #expect(!store.isPicked)
        // Signing out deletes the folder of the library.
        try FileManager.default.removeItem(at: file)
        await store.show(.fake("a"))
        #expect(words(store) == ["Hello"] && !store.isPicked)
    }
}
