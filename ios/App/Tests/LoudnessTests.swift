import AVFoundation
import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct LoudnessTests {
    private static func song(_ id: String, gain: Float?, album: Float? = nil, on name: String? = "al1") -> FfiTrack {
        var song = FfiTrack.fake(id)
        (song.rgTrackGain, song.rgAlbumGain, song.albumId) = (gain, album, name)
        return song
    }
    private func isNear(_ one: Float, _ other: Float) -> Bool { abs(one - other) < 0.002 }

    @Test func loudSongsGetQuieter() { #expect(isNear(volume(of: Self.song("a", gain: -6), .song, isAlbum: false), 0.501)) }
    @Test func quietSongsStayAsTheyAre() { #expect(volume(of: Self.song("a", gain: 4), .song, isAlbum: false) == 1) }
    @Test func nothingBecomesSilent() { #expect(volume(of: Self.song("a", gain: -300), .song, isAlbum: false) == 0.05) }

    @Test(arguments: [nil, Float.nan, .infinity, -.infinity]) func withoutDataNothingChanges(gain: Float?) {
        for balance in Balance.allCases { #expect(volume(of: Self.song("a", gain: gain, album: gain), balance, isAlbum: true) == 1) }
    }

    @Test func offChangesNothing() { #expect(volume(of: Self.song("a", gain: -6, album: -6), .off, isAlbum: true) == 1) }

    /// Louder than the file is not possible, and a song without data stays as it is.
    @Test(arguments: [(-3.0, -6, 0.355), (3, -6, 0.708), (6, -6, 1), (6, -2, 1), (6, nil, 1), (-6, nil, 1)] as [(Double, Float?, Float)])
    func theAdjustmentComesOnTop(adjustment: Double, gain: Float?, expected: Float) {
        #expect(isNear(volume(of: Self.song("a", gain: gain), .song, adjustment: adjustment, isAlbum: false), expected))
        #expect(volume(of: Self.song("a", gain: gain), .off, adjustment: adjustment, isAlbum: false) == 1)
    }

    @Test func oneKindStandsInForTheOther() {
        #expect(isNear(volume(of: Self.song("a", gain: nil, album: -6), .song, isAlbum: false), 0.501))
        #expect(isNear(volume(of: Self.song("a", gain: -6), .album, isAlbum: true), 0.501))
    }

    @Test func automaticKeepsAnAlbumTogether() {
        let song = Self.song("a", gain: -6, album: -12)
        #expect(isNear(volume(of: song, .automatic, isAlbum: true), 0.251) && isNear(volume(of: song, .automatic, isAlbum: false), 0.501))
    }

    @Test func anAlbumIsOneOnlyInItsOrder() {
        let albums = ["a": "1", "b": "1", "c": "2"]
        var queue = PlayQueue()
        queue.start(["a", "b"], at: 0, shuffled: false)
        #expect(queue.isAlbum(queue.entries[0]) { albums[$0] })
        // What Endless adds changes nothing for the album, and is not part of it.
        queue.appendEndless([(id: "c", reason: "")])
        #expect(queue.isAlbum(queue.entries[1]) { albums[$0] } && !queue.isAlbum(queue.entries[2]) { albums[$0] })
        queue.setShuffled(true)
        #expect(!queue.isAlbum(queue.entries[0]) { albums[$0] })
        queue.start(["a", "c"], at: 0, shuffled: false)
        #expect(!queue.isAlbum(queue.entries[0]) { albums[$0] })
        queue.start(["x"], at: 0, shuffled: false)
        #expect(!queue.isAlbum(queue.entries[0]) { albums[$0] })
    }

    // MARK: In the player

    private func bench() async throws -> PlayerBench {
        let bench = try await PlayerBench(songs: [Self.song("a", gain: -6), Self.song("b", gain: -12, on: "al2"), Self.song("c", gain: nil)])
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await bench.eventually { bench.engine.next != nil }
        return bench
    }

    @Test func eachSongHasItsOwnVolume() async throws {
        let bench = try await bench()
        #expect(isNear(try #require(bench.engine.volume), 0.501))
        bench.engine.finish()
        #expect(isNear(try #require(bench.engine.volume), 0.251))
    }

    @Test func aChangeInSettingsIsHeardAtOnce() async throws {
        let bench = try await bench()
        bench.connection.settings.balance = .off
        try await bench.eventually { bench.engine.volume == 1 }
        bench.engine.finish()
        #expect(bench.engine.volume == 1)
        bench.connection.settings.balance = .song
        try await bench.eventually { isNear(bench.engine.volume ?? 1, 0.251) }
    }

    @Test func theAdjustmentIsHeardAtOnce() async throws {
        let bench = try await bench()
        bench.connection.settings.volumeAdjustment = -6
        try await bench.eventually { isNear(bench.engine.volume ?? 1, 0.251) }
        bench.connection.settings.restoreVolume()
        try await bench.eventually { isNear(bench.engine.volume ?? 1, 0.501) }
    }

    @Test func downloadsAreBalancedToo() async throws {
        let bench = try await PlayerBench(songs: [Self.song("a", gain: -6)])
        bench.core.answers.files = ["a"]
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        try await bench.eventually { bench.player.isActive }
        #expect(isNear(try #require(bench.engine.volume), 0.501))
    }

    @Test func theChoiceIsKept() throws {
        let name = "LoudnessTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        #expect(AppSettings(defaults: defaults).balance == .automatic)
        AppSettings(defaults: defaults).balance = .album
        #expect(AppSettings(defaults: defaults).balance == .album)
    }
}
