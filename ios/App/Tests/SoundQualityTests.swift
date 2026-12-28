import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

private let flac = FfiTrack.fake("big", suffix: "flac", bitRate: 912, isLossless: true)

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct SoundQualityTests {
    @Test(arguments: [
        ("flac", 912, true, "FLAC"), ("mp3", 320, false, "MP3 320"), ("m4a", 320, false, "M4A 320"), ("mp3", nil, false, "MP3"),
        ("Opus", 0, false, "OPUS"), (" ", 320, false, nil), (nil, 320, false, nil), ("raw", nil, false, nil),
    ] as [(String?, Int64?, Bool, String?)])
    func namesTheFile(type: String?, rate: Int64?, isLossless: Bool, text: String?) {
        #expect(SoundQuality(type: type, kbps: rate, isLossless: isLossless)?.text == text)
    }

    @Test(arguments: [
        (24, 96000, "FLAC 24/96"), (16, 44100, "FLAC 16/44.1"), (24, 88200, "FLAC 24/88.2"), (24, 192_000, "FLAC 24/192"),
        (0, 44100, "FLAC"), (16, 0, "FLAC"),
    ])
    func detailsStandBehindTheType(bits: Int, rate: Int, text: String) throws {
        var quality = try #require(SoundQuality(type: "flac", kbps: 912, isLossless: true))
        quality.details = SoundDetails(bits: bits, rate: rate)
        #expect(quality.text == text)
    }

    @Test func aLossySongHasNoDetails() throws {
        var quality = try #require(SoundQuality(type: "mp3", kbps: 320, isLossless: false))
        quality.details = SoundDetails(bits: 16, rate: 44100)
        #expect(quality.text == "MP3 320" && quality.spoken == "MP3, 320 kilobits per second")
    }

    @Test func isSpokenInWords() throws {
        var quality = try #require(SoundQuality(type: "flac", kbps: 912, isLossless: true))
        #expect(quality.spoken == "FLAC")
        quality.details = SoundDetails(bits: 16, rate: 44100)
        #expect(quality.spoken == "FLAC, 16 bit, 44.1 kilohertz")
    }

    // MARK: What plays

    @Test func aConvertedSongIsNamedByWhatPlays() async throws {
        let bench = try await PlayerBench(songs: [flac])
        await bench.player.play([flac], at: 0, shuffled: false)
        #expect(bench.player.quality?.text == "FLAC")
        bench.connection.update(isOnline: true, isLimited: true)
        await bench.player.play([flac], at: 0, shuffled: false)
        #expect(bench.player.quality?.text == "MP3 320")
    }

    @Test func theQualityStaysWithTheSong() async throws {
        let second = FfiTrack.fake("next", suffix: "flac", bitRate: 900, isLossless: true)
        let bench = try await PlayerBench(songs: [flac, second])
        bench.connection.update(isOnline: true, isLimited: true)
        await bench.player.play([flac], at: 0, shuffled: false)
        bench.connection.update(isOnline: true, isLimited: false)
        #expect(bench.player.quality?.text == "MP3 320")
        bench.player.addToQueue([second])
        try await bench.eventually { bench.engine.next != nil }
        bench.player.next()
        #expect(bench.player.quality?.text == "FLAC")
    }

    @Test func aDownloadSaysWhatWasSaved() async throws {
        let song = FfiTrack.fake("a", suffix: "opus", bitRate: 130)
        let bench = try await PlayerBench(songs: [song])
        bench.core.answers.files = ["a"]
        await bench.player.play([song], at: 0, shuffled: false)
        #expect(bench.player.quality?.text == "MP3 320")
    }

    @Test func theFallbackSaysMP3() async throws {
        let bench = try await PlayerBench(songs: [flac])
        await bench.player.play([flac], at: 0, shuffled: false)
        let id = try #require(bench.engine.currentID)
        bench.engine.onEvent?(.failed(id))
        try await bench.eventually { bench.player.quality?.text == "MP3 320" }
    }

    /// As after a restart. The song has not been asked for yet.
    @Test func aWaitingSongSaysWhatWouldPlay() async throws {
        let bench = try await PlayerBench(songs: [flac])
        #expect(bench.player.quality == nil)
        var queue = PlayQueue()
        queue.start(["big"], at: 0, shuffled: false)
        bench.player.restore(queue, songs: [flac], position: 3)
        #expect(bench.player.quality?.text == "FLAC")
        bench.connection.update(isOnline: true, isLimited: true)
        #expect(bench.player.quality?.text == "MP3 320")
    }

    /// What another device plays is only known by the song's file.
    @Test func anotherDeviceShowsOnlyTheType() {
        #expect(SoundQuality(typeOf: flac)?.text == "FLAC")
        #expect(SoundQuality(typeOf: .fake("a", suffix: "mp3", bitRate: 320))?.text == "MP3")
        #expect(SoundQuality(typeOf: .fake("a", suffix: nil)) == nil)
    }
}
