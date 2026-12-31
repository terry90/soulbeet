import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class EndlessTests {
    private let bench: PlayerBench
    private let endless: Endless
    private let choices = Choices()
    private var clock = 0.0

    @MainActor @Observable
    final class Choices { var now = FfiEndlessSettings(enabled: true, feel: .balanced, batchSize: 5, triggerRemaining: 2, includeDiscovery: false) }

    init() async throws {
        let bench = try await PlayerBench(songs: ["a", "b", "c", "d", "e", "x", "y", "z"].map { .fake($0) })
        self.bench = bench
        weak var owner: EndlessTests?
        endless = Endless(
            player: bench.player, library: bench.library, choices: { [choices] in choices.now }, clock: { owner?.clock ?? 0 }
        ) { [session = bench.session] in session.core }
        owner = self
        bench.player.isDownloaded = { [core = bench.core] in core.answers.files.contains($0) }
        bench.core.answers.similar = [.success(["x", "y"])]
    }

    private var asked: [FfiEndlessRequest] { bench.core.answers.endlessAsked }
    private var order: [String] { bench.player.queue.entries.map(\.songID) }
    private func play(_ count: Int, at index: Int = 0) async {
        await bench.player.play(Array(bench.songs.prefix(count)), at: index, shuffled: false)
    }
    /// Long enough for an answer that must not come.
    private func pause() async throws { try await Task.sleep(for: .milliseconds(60)) }

    @Test func asksWhenTwoAreLeft() async throws {
        await play(4)
        try await pause()
        #expect(asked.isEmpty)
        bench.player.next()
        try await bench.eventually { self.order.count == 6 }
        let request = try #require(asked.first)
        #expect(request.count == 5 && request.feel == .balanced && request.includeDiscovery == false)
        #expect(Set(["a", "b", "c", "d"]).isSubset(of: request.excludeSongIds) && request.recentPlayedIds.first == "b")
        #expect(order == ["a", "b", "c", "d", "x", "y"] && !endless.isLooking)
        let queue = bench.player.queue
        #expect(queue.isEndless(queue.entries[4].id) && queue.reasons[queue.entries[4].id] == "Similar to x")
        bench.player.setShuffled(true)
        try await pause()
        #expect(asked.count == 1)
    }

    @Test func aQuickSkipCountsAsSkipped() async throws {
        await play(5)
        try await bench.eventually { self.bench.engine.next != nil }
        bench.engine.move(to: 10)
        bench.player.next()
        bench.engine.move(to: 45)
        bench.player.next()
        try await bench.eventually { !self.asked.isEmpty }
        #expect(asked[0].recentSkippedIds == ["a"] && asked[0].recentPlayedIds == ["c", "b"])
    }

    /// The last song ends while the server still thinks.
    @Test func theMusicGoesOnWhenTheAnswerIsLate() async throws {
        bench.core.answers.holdsEndless = true
        await play(1)
        try await bench.eventually { self.endless.isLooking }
        bench.engine.finish()
        #expect(bench.player.state == .loading && bench.player.currentSong?.id == "a" && asked.count == 1)
        bench.core.answers.holdsEndless = false
        try await bench.eventually { self.bench.player.currentSong?.id == "x" && self.bench.player.state == .playing }
        #expect(bench.engine.loaded == ["a/original", "x/original"])
    }

    @Test func pauseWhileItAsksStaysPaused() async throws {
        bench.core.answers.holdsEndless = true
        await play(1)
        try await bench.eventually { self.endless.isLooking }
        bench.player.next()
        bench.player.pause()
        bench.core.answers.holdsEndless = false
        try await bench.eventually { self.bench.player.currentSong?.id == "x" }
        #expect(bench.player.state == .paused)
    }

    @Test func nothingFoundEndsAsBefore() async throws {
        bench.core.answers.similar = []
        await play(2, at: 1)
        try await bench.eventually { self.endless.foundNothing }
        bench.engine.finish()
        #expect(bench.player.state == .paused && bench.player.currentSong?.id == "a" && asked.count == 1)
        bench.player.resume()
        try await bench.eventually { self.asked.count == 2 }
    }

    /// Otherwise a server that is away would be asked twice a second.
    /// In a small library it soon finds nothing more, but what it found is still to come.
    @Test func saysNothingWasFoundOnlyWithoutSongs() async throws {
        bench.core.answers.similar = [.success(["x"]), .success([])]
        await play(1)
        try await bench.eventually { self.order == ["a", "x"] && !self.endless.isLooking }
        // It looks again with the next change.
        bench.player.pause()
        bench.player.resume()
        try await bench.eventually { self.endless.foundNothing }
        #expect(order == ["a", "x"] && !endless.isOut)
        bench.player.next()
        try await bench.eventually { self.endless.foundNothing }
        #expect(endless.isOut)
    }

    @Test func aFailureWaitsAMoment() async throws {
        bench.core.answers.similar = [.failure(.Offline(detail: "")), .success(["x"])]
        await play(1)
        try await bench.eventually { self.asked.count == 1 && !self.endless.isLooking }
        bench.engine.move(to: 1)
        try await pause()
        #expect(asked.count == 1)
        clock += 16
        bench.engine.move(to: 17)
        try await bench.eventually { self.order == ["a", "x"] }
    }

    @Test func anAnswerForAnOlderQueueIsDropped() async throws {
        bench.core.answers.holdsEndless = true
        await play(1)
        try await bench.eventually { self.endless.isLooking }
        await play(5, at: 1)
        bench.core.answers.holdsEndless = false
        try await bench.eventually { !self.endless.isLooking }
        try await pause()
        #expect(order == ["a", "b", "c", "d", "e"])
    }

    @Test func offRemovesWhatItAdded() async throws {
        await play(1)
        try await bench.eventually { self.order == ["a", "x", "y"] }
        choices.now.enabled = false
        try await bench.eventually { self.order == ["a"] }
        try await pause()
        #expect(asked.count == 1)
    }

    @Test func offWhileItAsksAddsNothing() async throws {
        bench.core.answers.holdsEndless = true
        await play(1)
        try await bench.eventually { self.endless.isLooking }
        choices.now.enabled = false
        bench.core.answers.holdsEndless = false
        try await bench.eventually { !self.endless.isLooking }
        #expect(order == ["a"])
    }

    @Test(arguments: [PlayQueue.RepeatMode.one, .all])
    func repeatPausesIt(mode: PlayQueue.RepeatMode) async throws {
        bench.player.setRepeatMode(mode)
        await play(1)
        try await pause()
        #expect(asked.isEmpty && endless.isPaused)
        bench.player.setRepeatMode(.off)
        try await bench.eventually { self.order == ["a", "x", "y"] }
        #expect(!endless.isPaused)
    }

    @Test func nothingWithoutMusic() async throws {
        var queue = PlayQueue()
        queue.start(["a"], at: 0, shuffled: false)
        bench.player.restore(queue, songs: [bench.songs[0]], position: 10)
        try await pause()
        #expect(asked.isEmpty)
        bench.player.resume()
        try await bench.eventually { self.order == ["a", "x", "y"] }
    }

    @Test func offlineAsksForSongsOnThePhone() async throws {
        bench.core.answers.files = ["a", "y"]
        bench.connection.settings.isOfflineOnly = true
        await play(1)
        try await bench.eventually { self.order == ["a", "y"] }
        #expect(bench.core.answers.endlessOffline == [true])
    }

    @Test func hiddenAndUnknownSongsAreLeftOut() async throws {
        bench.core.answers.similar = [.success(["x", "gone", "a", "y"])]
        bench.library.hidden = ["x"]
        await play(1)
        try await bench.eventually { self.order == ["a", "y"] }
        #expect(asked[0].excludeSongIds.contains("x"))
    }

    @Test func waitsWhileUndoIsPossible() async throws {
        await play(5)
        bench.player.clearNext()
        try await pause()
        #expect(asked.isEmpty && bench.player.cleared == 4)
        bench.player.undoClear()
        try await pause()
        #expect(asked.isEmpty && order.count == 5)
    }

    /// Then the music matters more.
    @Test func aSongThatEndsMeanwhileDoesNotWait() async throws {
        await play(5)
        bench.player.clearNext()
        bench.engine.finish()
        try await bench.eventually { self.bench.player.currentSong?.id == "x" }
    }

    @Test func newSuggestionsReplaceTheOldOnes() async throws {
        bench.core.answers.similar = [.success(["x", "y"]), .success(["z"])]
        await play(1)
        try await bench.eventually { self.order == ["a", "x", "y"] }
        endless.refresh()
        try await bench.eventually { self.order == ["a", "z"] }
        #expect(Set(asked[1].excludeSongIds).isSuperset(of: ["a", "x", "y"]))
    }
}
