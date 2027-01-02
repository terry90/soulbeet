import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct QueueKeeperTests {
    private func saved(
        _ ids: [String], at index: UInt32, seconds: Double = 0, shuffle: [UInt32] = [], play: FfiActiveDiscoveryPlay? = nil
    ) -> FfiPersistedPlaybackSession {
        FfiPersistedPlaybackSession(
            queueTrackIds: ids, currentIndex: index, positionMs: UInt64(seconds * 1000), isPlaying: true, sourceLabel: nil,
            updatedAt: 0, shuffleOrder: shuffle, endlessIndices: [], pickIndices: [], activePlay: play)
    }

    @Test func bringsTheQueueBackPaused() async throws {
        let bench = try await PlayerBench()
        bench.core.answers.saved = saved(["a", "b", "c"], at: 1, seconds: 42)
        await bench.keeper.restore()
        #expect(bench.player.state == .paused && bench.player.currentSong?.id == "b" && bench.player.position == 42)
        #expect(bench.engine.loaded.isEmpty)
        bench.player.togglePlay()
        try await bench.eventually { bench.engine.loaded == ["b/original"] }
        #expect(bench.engine.starts == [42])
    }

    @Test func bringsTheShuffledOrderBack() async throws {
        let bench = try await PlayerBench()
        bench.core.answers.saved = saved(["a", "b", "c"], at: 2, shuffle: [1, 2, 0])
        await bench.keeper.restore()
        let player = bench.player
        #expect(player.queue.isShuffled && player.queue.entries.map(\.songID) == ["b", "c", "a"])
        #expect(player.currentSong?.id == "c")
        player.setShuffled(false)
        #expect(player.queue.entries.map(\.songID) == ["a", "b", "c"] && player.currentSong?.id == "c")
    }

    @Test func addedSongsStayInOrderAfterARestart() async throws {
        let bench = try await PlayerBench()
        await bench.keeper.restore()
        await bench.player.play(Array(bench.songs.prefix(2)), at: 0, shuffled: false)
        bench.player.addToQueue([bench.songs[2]])
        await bench.keeper.finishSaving()
        let next = try await PlayerBench()
        next.core.answers.saved = bench.core.answers.saved
        let keeper = QueueKeeper(player: next.player, reporter: next.reporter, library: next.library, defaults: bench.defaults) {
            next.session.core
        }
        await keeper.restore()
        next.player.addToQueue([next.songs[3]])
        #expect(next.player.queue.entries.map(\.songID) == ["a", "c", "d", "b"])
    }

    @Test func aStrangeShuffledOrderIsIgnored() async throws {
        let bench = try await PlayerBench()
        bench.core.answers.saved = saved(["a", "b", "c"], at: 1, shuffle: [1, 1, 9])
        await bench.keeper.restore()
        #expect(!bench.player.queue.isShuffled && bench.player.currentSong?.id == "b")
    }

    @Test func leavesOutSongsThatAreGone() async throws {
        let bench = try await PlayerBench()
        bench.core.answers.saved = saved(["a", "gone", "c"], at: 1, seconds: 42)
        await bench.keeper.restore()
        #expect(bench.player.queue.entries.map(\.songID) == ["a", "c"])
        #expect(bench.player.currentSong?.id == "c" && bench.player.position == 0)
    }

    @Test func restoresNothingWithoutSongs() async throws {
        let bench = try await PlayerBench(songs: [])
        bench.core.answers.saved = saved(["a"], at: 0)
        await bench.keeper.restore()
        #expect(bench.player.state == .stopped)
    }

    @Test func savesWhatItCanRestore() async throws {
        let bench = try await PlayerBench()
        await bench.keeper.restore()
        await bench.player.play(bench.songs, at: 2, shuffled: false)
        bench.player.setShuffled(true)
        bench.player.setRepeatMode(.all)
        bench.engine.move(to: 12.5)
        bench.player.togglePlay()
        await bench.keeper.finishSaving()
        let order = bench.player.queue.entries.map(\.songID)
        let session = try #require(bench.core.answers.saved)
        #expect(session.queueTrackIds == ["a", "b", "c", "d", "e"] && session.currentIndex == 2)
        #expect(session.positionMs == 12_500 && session.activePlay?.songId == "c")

        // As the app does. An open keeper would save the empty queue while it restores the old one.
        await bench.keeper.close()
        #expect(bench.core.answers.saved == session)
        await bench.keeper.restore()
        #expect(bench.player.queue.entries.map(\.songID) == order && bench.player.queue.repeatMode == .all)
        #expect(bench.player.currentSong?.id == "c" && bench.player.position == 12.5)
    }

    /// Otherwise the next start would continue a play that another device counts.
    @Test func aFreshPlayReplacesTheSavedOne() async throws {
        let bench = try await PlayerBench()
        await bench.keeper.restore()
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await bench.eventually { bench.player.state == .playing }
        bench.player.pause()
        await bench.keeper.finishSaving()
        #expect(bench.core.answers.saved?.activePlay != nil)
        bench.reporter.startFresh()
        await bench.keeper.finishSaving()
        #expect(bench.core.answers.saved?.activePlay == nil)
        #expect(bench.core.answers.saved?.queueTrackIds == bench.songs.map(\.id))
    }

    @Test func savesInOrder() async throws {
        let bench = try await PlayerBench()
        await bench.keeper.restore()
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        for _ in 0..<4 { bench.player.next() }
        await bench.keeper.finishSaving()
        let indices = bench.core.journal.all.filter { $0.hasPrefix("save abcde") }.map { $0.split(separator: " ")[2] }
        #expect(indices.last == "4" && indices == indices.sorted())
    }

    @Test func savesNothingBeforeTheOldQueueIsBack() async throws {
        let bench = try await PlayerBench()
        bench.core.answers.saved = saved(["a", "b"], at: 1)
        bench.player.close()
        await bench.keeper.finishSaving()
        #expect(!bench.core.journal.all.contains { $0.hasPrefix("save") })
    }

    @Test func signingOutStopsTheMusicBeforeTheLibraryGoes() async throws {
        let bench = try await PlayerBench()
        await bench.keeper.restore()
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        bench.session.beforeClosing = { [weak bench] in
            await bench?.keeper.close()
            bench?.core.journal.add("music \(bench?.engine.isPlaying == true ? "plays" : "stopped")")
        }
        try await bench.session.signOut()
        let steps = bench.core.journal.all
        let stopped = try #require(steps.firstIndex(of: "music stopped"))
        #expect(stopped < (try #require(steps.firstIndex(of: "shutdown"))))
        #expect(!steps[stopped...].contains { $0.hasPrefix("save") })
        #expect(bench.player.state == .stopped)
    }

    @Test func remembersThePlaylist() async throws {
        let bench = try await PlayerBench()
        bench.core.answers.members[.playlist(id: "p")] = ["a", "b"]
        await bench.keeper.restore()
        await bench.player.play(
            Array(bench.songs.prefix(2)), at: 0, shuffled: false, source: PlaylistSource(id: "p", songIDs: ["a", "b"]))
        await bench.keeper.finishSaving()
        #expect(bench.core.answers.saved?.sourceLabel == "p")

        let next = try await PlayerBench()
        next.core.answers.saved = bench.core.answers.saved
        next.core.answers.members[.playlist(id: "p")] = ["b", "a"]
        await next.keeper.restore()
        #expect(next.player.source == PlaylistSource(id: "p", songIDs: ["b", "a"]))
    }

    @Test func aPlaylistThatIsGoneIsForgotten() async throws {
        let bench = try await PlayerBench()
        var session = saved(["a", "b"], at: 0)
        session.sourceLabel = "p"
        bench.core.answers.saved = session
        bench.core.answers.members[.playlist(id: "p")] = []
        await bench.keeper.restore()
        #expect(bench.player.currentSong?.id == "a" && bench.player.source == nil)
    }

    /// The library knows no playlist of that name.
    @Test func remembersTheMood() async throws {
        let bench = try await PlayerBench()
        let mood = MoodLists.Quick(id: "steady", title: "", subtitle: "", filter: MoodFilter()).sourceID
        var session = saved(["a", "b"], at: 0)
        session.sourceLabel = mood
        bench.core.answers.saved = session
        bench.core.answers.members[.playlist(id: mood)] = []
        await bench.keeper.restore()
        #expect(bench.player.source == PlaylistSource(id: mood, songIDs: ["a", "b"]))
    }
}
