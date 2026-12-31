import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ListenRecorderTests {
    private func bench() async throws -> PlayerBench {
        let songs = ["a", "b", "c", "d"].map { FfiTrack.fake($0, album: $0 == "d" ? "y" : "x") }
        return try await PlayerBench(songs: songs)
    }

    /// What was recorded, such as "a playlist:p #0 3000".
    private func heard(_ bench: PlayerBench) async -> [String] {
        await bench.recorder.finishWriting()
        return bench.core.journal.all.filter { $0.hasPrefix("heard ") }.map { String($0.dropFirst(6)) }
    }

    private func sent(_ bench: PlayerBench) -> Int { bench.core.journal.all.count { $0 == "send places" } }

    @Test func recordsAfterThreeSecondsAndThenNowAndThen() async throws {
        let bench = try await bench()
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        bench.engine.move(to: 2.9)
        #expect(await heard(bench).isEmpty)
        bench.engine.move(to: 3)
        bench.time += 14
        bench.engine.move(to: 17)
        #expect(await heard(bench) == ["a album #0 3000"])
        bench.time += 1
        bench.engine.move(to: 18)
        #expect(await heard(bench) == ["a album #0 3000", "a album #0 18000"])
        #expect(sent(bench) == 0)
        bench.player.togglePlay()
        #expect(await heard(bench).count == 3)
        #expect(sent(bench) == 1)
    }

    @Test func recordsTheEndOfASong() async throws {
        let bench = try await bench()
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await bench.eventually { bench.engine.next != nil }
        bench.engine.move(to: 3)
        bench.engine.move(to: 199)
        bench.engine.finish()
        #expect(await heard(bench) == ["a album #0 3000", "a album #0 199000"])
        #expect(sent(bench) == 1)
        bench.player.next()
        try await bench.eventually { bench.player.currentSong?.id == "c" }
        // "b" was not heard.
        #expect(await heard(bench).count == 2)
    }

    @Test func seekingWhilePausedRecordsNothing() async throws {
        let bench = try await bench()
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        bench.player.togglePlay()
        bench.player.seek(to: 60)
        bench.engine.move(to: 60)
        bench.time += 60
        bench.engine.move(to: 60)
        #expect(await heard(bench).isEmpty)
    }

    @Test func namesThePlaylistAndThePlaceInIt() async throws {
        let bench = try await bench()
        let source = PlaylistSource(id: "p", songIDs: ["a", "b", "c", "d"])
        await bench.player.play(bench.songs, at: 2, shuffled: false, source: source)
        bench.player.setShuffled(true)
        #expect(bench.player.queue.entries.first?.songID == "c")
        bench.engine.move(to: 5)
        #expect(await heard(bench) == ["c playlist:p #2 5000"])
        // An album or a list of songs has no source.
        await bench.player.play(bench.songs, at: 3, shuffled: false)
        bench.engine.move(to: 5)
        #expect(await heard(bench).last == "d album #0 5000")
        #expect(bench.player.source == nil)
    }

    @Test func aSongThatIsInAPlaylistTwiceKeepsItsPlace() async throws {
        let bench = try await bench()
        let songs = [bench.songs[0], bench.songs[1], bench.songs[0]]
        bench.core.answers.members[.playlist(id: "p")] = ["a", "b", "a"]
        await bench.player.play(songs, at: 2, shuffled: false, source: PlaylistSource(id: "p", songIDs: ["a", "b", "a"]))
        bench.engine.move(to: 5)
        #expect(await heard(bench) == ["a playlist:p #2 5000"])
    }

    /// The website shows the playlist in the server's order.
    @Test func tellsTheServersPlaceOfASortedPlaylist() async throws {
        let bench = try await bench()
        let ids = ["d", "c", "b", "a"]
        await bench.player.play(bench.songs.reversed(), at: 0, shuffled: false, source: PlaylistSource(id: "p", songIDs: ids))
        bench.engine.move(to: 5)
        #expect(await heard(bench) == ["d playlist:p #3 5000"])
    }

    /// The core would replace the playlist's place with a song that is not in it.
    @Test func aSongFromElsewhereCountsForItsAlbum() async throws {
        let bench = try await bench()
        await bench.player.play([bench.songs[0]], at: 0, shuffled: false, source: PlaylistSource(id: "p", songIDs: ["a"]))
        bench.player.addToQueue([bench.songs[2]])
        bench.player.next()
        try await bench.eventually { bench.engine.loaded.last == "c/original" && bench.player.state == .playing }
        bench.engine.move(to: 4)
        #expect(await heard(bench) == ["c album #2 4000"])
    }

    /// Someone took it out of the playlist while it was playing.
    @Test func aSongThatLeftThePlaylistCountsForItsAlbum() async throws {
        let bench = try await bench()
        bench.core.answers.members[.playlist(id: "p")] = ["a", "b"]
        await bench.player.play(bench.songs, at: 2, shuffled: false, source: PlaylistSource(id: "p", songIDs: ["a", "b", "c", "d"]))
        bench.engine.move(to: 5)
        #expect(await heard(bench) == ["c album #2 5000"])
    }

    @Test func sendsNothingOffline() async throws {
        let bench = try await bench()
        bench.core.answers.files = ["a"]
        bench.player.isDownloaded = { $0 == "a" }
        bench.connection.update(isOnline: false, isLimited: false)
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        bench.engine.move(to: 4)
        bench.player.togglePlay()
        #expect(await !heard(bench).isEmpty)
        #expect(sent(bench) == 0)
    }

    @Test func flushRecordsWhatPlays() async throws {
        let bench = try await bench()
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        bench.engine.move(to: 3)
        bench.engine.move(to: 9)
        await bench.recorder.flush()
        #expect(await heard(bench) == ["a album #0 3000", "a album #0 9000"])
    }

    @Test func continuesInTheMiddle() async throws {
        let bench = try await bench()
        await bench.player.play(bench.songs, at: 1, shuffled: false, from: 42)
        #expect(bench.engine.starts == [42] && bench.player.position == 42)
        // Another song begins, so the place means nothing.
        bench.player.isDownloaded = { $0 == "c" }
        bench.core.answers.files = ["c"]
        bench.connection.update(isOnline: false, isLimited: false)
        await bench.player.play(bench.songs, at: 1, shuffled: true, from: 42)
        #expect(bench.player.currentSong?.id == "c" && bench.engine.starts.last == 0)
    }
}
