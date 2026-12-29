import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// The cases of Android's ScrobbleTracker.
struct PlayCounterTests {
    private final class Clock {
        var seconds = 0.0
    }

    private let clock = Clock()
    private let history = FfiDiscoveryHistory(server: "s", userId: "u", sessionId: "x", enabled: true, generation: 7)

    private func counter() -> PlayCounter {
        PlayCounter(
            now: { [clock] in Date(timeIntervalSince1970: 1_000 + clock.seconds) }, clock: { [clock] in clock.seconds })
    }

    /// Plays in steps of half a second and returns when the song counted.
    private func play(
        _ counter: inout PlayCounter, for seconds: Double, of duration: Double, history: FfiDiscoveryHistory? = nil
    ) -> [(at: Double, play: Play)] {
        var plays: [(Double, Play)] = []
        for _ in 0..<Int(seconds * 2) {
            if let play = counter.tick(isPlaying: true, duration: duration, history: history) {
                plays.append((clock.seconds, play))
            }
            clock.seconds += 0.5
        }
        if let play = counter.tick(isPlaying: false, duration: duration, history: history) {
            plays.append((clock.seconds, play))
        }
        return plays
    }

    @Test(arguments: [(200.0, 100.0), (1200, 240), (30, 15), (31, 15.5)])
    func countsAfterHalfOrFourMinutes(duration: Double, expected: Double) {
        var counter = counter()
        counter.start(songID: "a", isDiscovery: false)
        let plays = play(&counter, for: duration, of: duration)
        #expect(plays.count == 1 && plays.first?.at == expected)
    }

    @Test(arguments: [0.0, 29, 29.9])
    func shortSongsNeverCount(duration: Double) {
        var counter = counter()
        counter.start(songID: "a", isDiscovery: false)
        #expect(play(&counter, for: 60, of: duration).isEmpty)
    }

    @Test func pausesAddNothing() {
        var counter = counter()
        counter.start(songID: "a", isDiscovery: false)
        let before = play(&counter, for: 99, of: 200)
        clock.seconds += 5_000
        let paused = counter.tick(isPlaying: false, duration: 200, history: nil)
        let after = play(&counter, for: 0.5, of: 200)
        #expect(before.isEmpty && paused == nil && after.isEmpty)
        #expect(play(&counter, for: 1, of: 200).count == 1)
    }

    @Test func reportsTheTimeTheSongStarted() {
        clock.seconds = 50
        var counter = counter()
        counter.start(songID: "a", isDiscovery: false)
        let plays = play(&counter, for: 150, of: 200)
        #expect(plays.first?.play == .library(.scrobble(songId: "a", submission: true, playedAtUnix: 1_050)))
    }

    @Test func aRepeatedSongCountsAgain() {
        var counter = counter()
        for _ in 0..<2 {
            counter.start(songID: "a", isDiscovery: false)
            #expect(play(&counter, for: 200, of: 200).count == 1)
        }
    }

    @Test func aDiscoveryPlayGoesItsOwnWay() throws {
        var counter = counter()
        counter.start(songID: "a", isDiscovery: true)
        let plays = play(&counter, for: 150, of: 200, history: history)
        guard case .discovery(let play) = try #require(plays.first?.play) else {
            Issue.record("not a Discovery play")
            return
        }
        #expect(play.songId == "a" && play.generation == 7 && play.startedAtMs == 1_000_000 && !play.playId.isEmpty)
        #expect(play.expectedServer == "s" && play.expectedUserId == "u" && play.expectedSessionId == "x")
    }

    @Test func aDiscoveryPlayNeedsPermission() {
        var off = history
        off.enabled = false
        for policy in [nil, off] {
            var counter = counter()
            counter.start(songID: "a", isDiscovery: true)
            #expect(play(&counter, for: 200, of: 200, history: policy).isEmpty)
        }
    }

    @Test func permissionThatChangesDuringTheSongIsGone() {
        var newer = history
        newer.generation = 8
        var counter = counter()
        counter.start(songID: "a", isDiscovery: true)
        #expect(play(&counter, for: 50, of: 200, history: history).isEmpty)
        #expect(play(&counter, for: 5, of: 200, history: newer).isEmpty)
        #expect(play(&counter, for: 140, of: 200, history: history).isEmpty)
    }

    @Test func anUnknownKindWaitsForTheAnswer() {
        var counter = counter()
        counter.start(songID: "a", isDiscovery: nil)
        #expect(play(&counter, for: 150, of: 200).isEmpty)
        counter.setKind(isDiscovery: nil)
        #expect(play(&counter, for: 1, of: 200).isEmpty)
        counter.setKind(isDiscovery: false)
        #expect(play(&counter, for: 1, of: 200).count == 1)
    }

    @Test func aSongKeptWhileItPlaysStaysADiscoveryPlay() {
        var counter = counter()
        counter.start(songID: "a", isDiscovery: true)
        counter.setKind(isDiscovery: false)
        #expect(play(&counter, for: 200, of: 200).isEmpty)
    }

    @Test func continuesASavedPlay() {
        var first = counter()
        first.start(songID: "a", isDiscovery: false)
        #expect(play(&first, for: 80, of: 200).isEmpty)
        clock.seconds += 86_400
        var second = counter()
        second.start(songID: "a", isDiscovery: false, resuming: first.snapshot)
        let plays = play(&second, for: 100, of: 200)
        #expect(plays.count == 1 && plays.first?.play == .library(.scrobble(songId: "a", submission: true, playedAtUnix: 1_000)))
        var third = counter()
        third.start(songID: "a", isDiscovery: false, resuming: second.snapshot)
        #expect(play(&third, for: 200, of: 200).isEmpty)
    }

    @Test func aSavedPlayOfAnotherSongIsIgnored() {
        var first = counter()
        first.start(songID: "a", isDiscovery: false)
        _ = play(&first, for: 200, of: 200)
        var second = counter()
        second.start(songID: "b", isDiscovery: false, resuming: first.snapshot)
        #expect(play(&second, for: 200, of: 200).count == 1)
    }
}
