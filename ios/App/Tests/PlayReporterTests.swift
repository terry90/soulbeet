import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PlayReporterTests {
    private final class Clock {
        var seconds = 0.0
    }

    private func bench(_ clock: Clock) async throws -> PlayerBench {
        let bench = try await PlayerBench()
        bench.reporter.counter = PlayCounter(now: { .now }, clock: { clock.seconds })
        return bench
    }

    private func listen(_ bench: PlayerBench, _ clock: Clock, seconds: Int) {
        for _ in 0..<seconds {
            clock.seconds += 1
            bench.engine.move(to: bench.engine.position + 1)
        }
    }

    private func plays(_ bench: PlayerBench) -> [String] { bench.core.journal.all.filter { $0.contains("play ") } }

    @Test func sendsAPlayOnceAndAtOnce() async throws {
        let clock = Clock()
        let bench = try await bench(clock)
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(50))
        listen(bench, clock, seconds: 99)
        #expect(plays(bench).isEmpty)
        listen(bench, clock, seconds: 60)
        try await bench.eventually { bench.core.journal.all.contains("drain waiting") }
        #expect(plays(bench) == ["play a true"])
    }

    @Test func skippingToTheEndDoesNotCount() async throws {
        let clock = Clock()
        let bench = try await bench(clock)
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(50))
        listen(bench, clock, seconds: 10)
        bench.player.seek(to: 195)
        listen(bench, clock, seconds: 5)
        bench.engine.finish()
        try await Task.sleep(for: .milliseconds(50))
        #expect(plays(bench).isEmpty)
    }

    @Test func everyRepeatCounts() async throws {
        let clock = Clock()
        let bench = try await bench(clock)
        await bench.player.play([bench.songs[0]], at: 0, shuffled: false)
        bench.player.setRepeatMode(.one)
        for round in 1...2 {
            try await bench.eventually { bench.engine.next != nil }
            listen(bench, clock, seconds: 150)
            bench.engine.finish()
            try await bench.eventually { plays(bench).count == round }
        }
    }

    @Test func aSecondAttemptIsStillTheSamePlay() async throws {
        let clock = Clock()
        let bench = try await bench(clock)
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(50))
        listen(bench, clock, seconds: 60)
        bench.engine.fail()
        try await bench.eventually { bench.engine.loaded.last == "a/mp3320" && bench.player.state == .playing }
        listen(bench, clock, seconds: 50)
        try await bench.eventually { plays(bench) == ["play a true"] }
    }

    @Test func aDiscoverySongUsesTheOtherWay() async throws {
        let clock = Clock()
        let bench = try await bench(clock)
        bench.core.answers.isDiscovery = true
        bench.core.answers.history = FfiDiscoveryHistory(
            server: "s", userId: "u", sessionId: "x", enabled: true, generation: 1)
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(50))
        listen(bench, clock, seconds: 120)
        try await bench.eventually { bench.core.journal.all.contains("drain discovery") }
        #expect(plays(bench) == ["discovery play a"])
    }

    @Test func aRestoredSongContinuesItsPlay() async throws {
        let clock = Clock()
        let bench = try await bench(clock)
        bench.core.answers.saved = FfiPersistedPlaybackSession(
            queueTrackIds: ["a"], currentIndex: 0, positionMs: 80_000, isPlaying: false, sourceLabel: nil, updatedAt: 0,
            shuffleOrder: [], endlessIndices: [], pickIndices: [],
            activePlay: FfiActiveDiscoveryPlay(
                playId: "p", songId: "a", discoveryTrackId: nil, startedAtMs: 5_000, expectedServer: "",
                expectedUserId: "", generation: nil, isPreview: false, listenedMs: 80_000, submitted: false))
        await bench.keeper.restore()
        bench.player.togglePlay()
        try await bench.eventually { bench.player.state == .playing }
        listen(bench, clock, seconds: 25)
        try await bench.eventually { plays(bench) == ["play a true"] }
    }

    /// The music moved to another device, which counts from there.
    @Test func aFreshStartCountsFromZero() async throws {
        let clock = Clock()
        let bench = try await bench(clock)
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(50))
        listen(bench, clock, seconds: 90)
        bench.player.pause()
        bench.reporter.startFresh()
        #expect(bench.reporter.counter.snapshot == nil)
        bench.player.resume()
        listen(bench, clock, seconds: 90)
        try await Task.sleep(for: .milliseconds(50))
        #expect(plays(bench).isEmpty)
        listen(bench, clock, seconds: 20)
        try await bench.eventually { plays(bench) == ["play a true"] }
    }
}
