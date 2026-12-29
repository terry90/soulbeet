import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ArrivingMusicTests {
    private let all: DeviceBench
    private var core: FakeCore { all.core }
    private var player: PlayerService { all.player }
    private var receipt: FfiMoveReceipt? { core.answers.reports.last?.receipt }

    init() async throws { all = try await DeviceBench() }

    private func send(_ music: FfiPlaybackSnapshot, move: String? = "m1") {
        core.hear(.transferPlayback(fromDeviceId: "kitchen", snapshot: music, moveId: move))
    }

    private var ids: [String] { player.queue.entries.map(\.songID) }

    @Test func playsAtTheSamePlace() async throws {
        send(.fake(["c", "d", "e"], at: 1, seconds: 73, isPlaying: true, shuffled: true))
        try await all.eventually { player.state == .playing && receipt?.settled == true }
        #expect(player.currentSong?.id == "d" && all.engine.starts == [73] && ids.first == "d" && Set(ids) == ["c", "d", "e"])
        #expect(player.queue.isShuffled && receipt?.moveId == "m1")
    }

    @Test func aQueueThatArrivesKeepsItsEndlessSongs() async throws {
        var music = FfiPlaybackSnapshot.fake(["c", "ghost", "d", "e"], isPlaying: true)
        music.queueEndless = [false, false, false, true]
        send(music)
        try await all.eventually { player.state == .playing }
        #expect(ids == ["c", "d", "e"] && player.queue.entries.map { player.queue.isEndless($0.id) } == [false, false, true])
    }

    @Test func pausedMusicStaysPausedAndAnswers() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        send(.fake(["c", "d"], at: 0, seconds: 73))
        try await all.eventually { receipt?.settled == true }
        #expect(player.state == .paused && player.position == 73 && all.engine.loaded == ["a/original"])
    }

    @Test func theSameMoveTwiceStartsOnce() async throws {
        send(.fake(["c"], seconds: 73, isPlaying: true))
        try await all.eventually { player.state == .playing }
        player.seek(to: 100)
        send(.fake(["c"], seconds: 73, isPlaying: true))
        try await all.quiet()
        #expect(player.position == 100 && all.engine.loaded.count == 1)
    }

    @Test func theNewestArrivalWins() async throws {
        core.answers.holdsLookups = true
        core.answers.songsOnServer = [.fake("x")]
        send(.fake(["x"], isPlaying: true), move: "m1")
        try await all.eventually { all.count("look up x") == 1 }
        send(.fake(["c"], isPlaying: true), move: "m2")
        try await all.eventually { player.currentSong?.id == "c" && player.state == .playing }
        core.answers.holdsLookups = false
        try await all.quiet()
        #expect(player.currentSong?.id == "c" && all.engine.loaded == ["c/original"])
    }

    @Test func playingSomethingHereStopsAnArrival() async throws {
        core.answers.holdsLookups = true
        core.answers.songsOnServer = [.fake("x")]
        send(.fake(["x"], isPlaying: true))
        try await all.eventually { all.count("look up x") == 1 }
        await player.play(all.bench.songs, at: 0, shuffled: false)
        core.answers.holdsLookups = false
        try await all.quiet()
        #expect(player.currentSong?.id == "a" && player.state == .playing)
    }

    @Test func aPauseStopsAnArrivalThatLoads() async throws {
        core.answers.holdsLookups = true
        core.answers.songsOnServer = [.fake("x")]
        send(.fake(["x"], isPlaying: true))
        try await all.eventually { all.count("look up x") == 1 }
        core.hear(.pause)
        try await all.quiet()
        core.answers.holdsLookups = false
        try await all.quiet()
        #expect(player.queue.current == nil && all.engine.loaded.isEmpty)
    }

    @Test func looksUpSongsItDoesNotKnow() async throws {
        core.answers.songsOnServer = [.fake("x"), .fake("y")]
        send(.fake(["a", "x", "y", "x"], at: 1, isPlaying: true))
        try await all.eventually { player.state == .playing }
        #expect(ids == ["a", "x", "y", "x"] && player.currentSong?.id == "x" && player.notice == nil)
        #expect(all.count("look up x") == 1 && all.count("look up a") == 0)
    }

    @Test func leavesOutSongsNobodyKnows() async throws {
        send(.fake(["ghost", "a", "ghost", "b"], at: 1, isPlaying: true))
        try await all.eventually { player.state == .playing }
        #expect(ids == ["a", "b"] && player.currentSong?.id == "a")
        #expect(player.notice == "Some songs could not be found.")
    }

    @Test func anUnknownSongIsNotAnswered() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        player.pause()
        send(.fake(["ghost", "b"], at: 0, isPlaying: true))
        try await all.eventually { player.notice == "This song could not be found." }
        try await all.quiet()
        #expect(ids == ["a", "b", "c", "d", "e"] && player.state == .paused && receipt?.settled != true)
    }

    @Test func aMovedSongCountsOnce() async throws {
        var music = FfiPlaybackSnapshot.fake(["c"], seconds: 90, isPlaying: true)
        music.activePlay = FfiActiveDiscoveryPlay(
            playId: "p", songId: "c", discoveryTrackId: nil, startedAtMs: 5, expectedServer: "", expectedUserId: "",
            generation: nil, isPreview: false, listenedMs: 90_000, submitted: false)
        send(music)
        try await all.eventually { player.state == .playing }
        #expect(all.bench.reporter.counter.snapshot?.listenedMs ?? 0 >= 90_000)
        #expect(all.bench.reporter.counter.snapshot?.playId == "p")
    }

    // MARK: A connection that breaks

    @Test func aLostConnectionHoldsWhatHasNotStarted() async throws {
        all.engine.playsAtOnce = false
        let music = FfiPlaybackSnapshot.fake(["c"], seconds: 73, isPlaying: true)
        send(music)
        try await all.eventually { all.engine.loaded.count == 1 }
        core.hear([], connected: false)
        try await all.eventually { player.state == .paused }
        // The server still waits for the answer.
        var waited = music
        waited.receipt = FfiMoveReceipt(moveId: "m1", settled: false)
        all.engine.playsAtOnce = true
        all.hear([.fake("kitchen")], own: waited, active: "me")
        try await all.eventually { player.state == .playing }
    }

    @Test func afterTheBreakNobodyMayWaitAnyMore() async throws {
        all.engine.playsAtOnce = false
        send(.fake(["c"], seconds: 73, isPlaying: true))
        try await all.eventually { all.engine.loaded.count == 1 }
        core.hear([], connected: false)
        try await all.eventually { player.state == .paused }
        all.clock += 60_000
        all.hear([.fake("kitchen")], active: "kitchen")
        try await all.quiet()
        #expect(player.state == .paused)
    }

    @Test func aBreakLeavesOwnMusicAlone() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        core.hear([], connected: false)
        try await all.quiet()
        all.hear([.fake("kitchen")])
        try await all.quiet()
        #expect(player.state == .playing && all.engine.loaded == ["a/original"])
    }

    // MARK: Songs from whoever controls the iPhone

    @Test func anotherDeviceStartsAnAlbum() async throws {
        core.hear(.loadQueue(songIds: ["b", "c", "d"], startIndex: 1, startPositionMs: 5000, autoplay: true))
        try await all.eventually { player.state == .playing }
        #expect(ids == ["b", "c", "d"] && player.currentSong?.id == "c" && all.engine.starts == [5])
    }

    @Test func aShuffledAlbumBeginsWithItsSong() async throws {
        core.hear(.setShuffle(enabled: true))
        core.hear(.loadQueue(songIds: ["a", "b", "c", "d", "e"], startIndex: 2, startPositionMs: 0, autoplay: true))
        try await all.eventually { player.state == .playing }
        #expect(player.queue.isShuffled && ids.first == "c" && Set(ids) == ["a", "b", "c", "d", "e"])
    }

    @Test func addsAndReplacesWhatFollows() async throws {
        await player.play(Array(all.bench.songs.prefix(2)), at: 0, shuffled: false)
        core.hear(.enqueueNext(songIds: ["c"], takenOut: nil))
        core.hear(.enqueueLast(songIds: ["d", "e"]))
        try await all.eventually { ids == ["a", "c", "b", "d", "e"] }
        core.hear(.replaceUpcoming(songIds: ["b"]))
        try await all.eventually { ids == ["a", "b"] }
        #expect(player.state == .playing && player.currentSong?.id == "a")
    }

    /// A pause from elsewhere is no reason to lose a song that was added just before.
    @Test func aPauseKeepsWhatWasAdded() async throws {
        await player.play(Array(all.bench.songs.prefix(1)), at: 0, shuffled: false)
        core.answers.holdsLookups = true
        core.answers.songsOnServer = [.fake("x")]
        core.hear(.enqueueLast(songIds: ["x"]))
        try await all.eventually { all.count("look up x") == 1 }
        core.hear(.pause)
        core.answers.holdsLookups = false
        try await all.eventually { ids == ["a", "x"] && player.state == .paused }
    }

    // MARK: From a device that is away

    @Test func takesMusicWithoutAskingAnybody() async throws {
        all.arriving.take(.fake(["d"], seconds: 20, isPlaying: true), from: "kitchen")
        try await all.eventually { player.state == .playing }
        #expect(player.currentSong?.id == "d" && receipt == nil)
    }
}
