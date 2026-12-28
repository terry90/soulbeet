import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct PlaybackReportTests {
    private let now = Date(timeIntervalSince1970: 1_000)

    private func report(
        _ ids: [String], at index: Int = 0, position: Double = 0, isPlaying: Bool = true, play: FfiActiveDiscoveryPlay? = nil
    ) -> FfiPlaybackSnapshot {
        playbackReport(
            queue: PlayQueue(arriving: ids, at: index, shuffled: false, repeatMode: .all),
            songs: Dictionary(ids.map { ($0, .fake($0)) }) { first, _ in first }, position: position, duration: 200,
            isPlaying: isPlaying, volume: 0.5, play: play, receipt: nil, now: now)
    }

    private func play(of id: String) -> FfiActiveDiscoveryPlay {
        FfiActiveDiscoveryPlay(
            playId: "p", songId: id, discoveryTrackId: nil, startedAtMs: 0, expectedServer: "", expectedUserId: "",
            generation: nil, isPreview: false, listenedMs: 5_000, submitted: false)
    }

    @Test func reportsTheSongTheQueueAndThePlace() {
        let report = report(["a", "b", "c"], at: 1, position: 73.5)
        #expect(report.songId == "b" && report.title == "Song b" && report.artist == "Artist" && report.isPlaying)
        #expect(report.positionMs == 73_500 && report.durationMs == 200_000 && report.updatedAtMs == 1_000_000)
        #expect(report.queueSongIds == ["a", "b", "c"] && report.queueIndex == 1 && report.queueWindowStart == 0)
        #expect(report.queueTracks.map(\.title) == ["Song a", "Song b", "Song c"] && report.queueTracksOffset == 0)
        #expect(report.repeatMode == .all && !report.shuffle && !report.endless && report.volume == 0.5)
        #expect(report.starred == false && report.rating == 0)
    }

    @Test func aLongQueueSendsAWindowAroundTheSong() {
        let report = report((0..<2000).map(String.init), at: 1000)
        #expect(report.queueSongIds.count == 500 && report.queueWindowStart == 900 && report.queueIndex == 100)
        #expect(report.queueTracks.count == 100 && report.queueTracksOffset == 980)
        #expect(report.queueSongIds[100] == "1000" && report.queueTracks[20].songId == "1000")
    }

    @Test func theWindowEndsWithTheQueue() {
        let report = report((0..<2000).map(String.init), at: 1990)
        #expect(report.queueSongIds.count == 500 && report.queueWindowStart == 1500 && report.queueIndex == 490)
    }

    @Test func anEmptyPlayerReportsNoSong() {
        let report = report([], isPlaying: false)
        #expect(report.songId == nil && report.title == nil && report.queueSongIds.isEmpty && report.starred == nil)
    }

    /// A stream does not always know its length.
    @Test func aStrangeTimeIsNoTime() {
        let report = playbackReport(
            queue: PlayQueue(arriving: ["a"], at: 0, shuffled: false, repeatMode: .off), songs: [:], position: .nan,
            duration: .infinity, isPlaying: true, volume: .nan, play: nil, receipt: nil, now: now)
        #expect(report.positionMs == 0 && report.durationMs == 0 && report.volume == 1 && report.songId == "a")
    }

    @Test func onlyThePlayOfThisSongIsReported() {
        #expect(report(["a"], play: play(of: "a")).activePlay?.listenedMs == 5_000)
        #expect(report(["a"], play: play(of: "b")).activePlay == nil)
    }

    @Test func theReportNamesEndlessSongs() {
        var queue = PlayQueue(arriving: ["a", "b"], at: 0, shuffled: false, repeatMode: .off)
        queue.appendEndless([("x", "Similar to a")])
        func report(_ queue: PlayQueue, isEndless: Bool) -> FfiPlaybackSnapshot {
            playbackReport(
                queue: queue, songs: [:], position: 0, duration: 0, isPlaying: true, volume: 1, isEndless: isEndless, play: nil,
                receipt: nil, now: now)
        }
        #expect(report(queue, isEndless: true).queueEndless == [false, false, true] && report(queue, isEndless: true).endless)
        #expect(!report(queue, isEndless: false).endless)
        let long = PlayQueue(arriving: (0..<2000).map(String.init), at: 1000, shuffled: false, repeatMode: .off)
        #expect(report(long, isEndless: true).queueEndless.count == 500)
    }
}
