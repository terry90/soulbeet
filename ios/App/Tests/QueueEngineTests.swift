import AVFoundation
import Testing

@testable import Soulbeet

/// The real player, with short silent files.
@MainActor
@Suite(.serialized, .timeLimit(.minutes(1)))
final class QueueEngineTests {
    private let engine = QueueEngine()
    private var events: [EngineEvent] = []
    private let folder = URL.temporaryDirectory.appending(path: "QueueEngineTests-\(UUID().uuidString)")
    private let one = UUID()
    private let two = UUID()

    init() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        engine.onEvent = { [weak self] event in
            if event != .moved, event != .waiting, self?.events.last != event { self?.events.append(event) }
        }
    }

    isolated deinit {
        engine.stop()
        try? FileManager.default.removeItem(at: folder)
    }

    private func sound(seconds: Double) throws -> AVURLAsset {
        let url = folder.appending(path: "\(UUID().uuidString).wav")
        let file = try AVAudioFile(
            forWriting: url,
            settings: [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 44_100, AVNumberOfChannelsKey: 1])
        let frames = AVAudioFrameCount(seconds * 44_100)
        let buffer = try #require(AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames))
        buffer.frameLength = frames
        try file.write(from: buffer)
        return AVURLAsset(url: url, options: [AVURLAssetPreferPreciseDurationAndTimingKey: true])
    }

    private func eventually(_ condition: () -> Bool, _ line: SourceLocation = #_sourceLocation) async throws {
        for _ in 0..<800 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(events) at \(engine.position)", sourceLocation: line)
    }

    @Test func playsTwoSongsInOrder() async throws {
        engine.load(try sound(seconds: 1), id: one, at: 0)
        engine.setNext(try sound(seconds: 1), id: two)
        engine.play()
        try await eventually { events.contains(.finished(two)) }
        #expect(events == [.playing, .finished(one), .started(two), .playing, .finished(two)])
    }

    @Test func reportsPlayingAfterSkippingToThePreparedSong() async throws {
        engine.load(try sound(seconds: 20), id: one, at: 0)
        engine.play()
        try await eventually { events == [.playing] }
        engine.setNext(try sound(seconds: 20), id: two)
        try await Task.sleep(for: .milliseconds(300))
        events = []
        engine.skipToNext()
        engine.play()
        try await eventually { events.last == .playing }
        #expect(!events.contains(.started(two)) && engine.position < 2)
    }

    @Test func theNextSongHasItsOwnVolume() async throws {
        engine.load(try sound(seconds: 1), id: one, at: 0, volume: 0.5)
        engine.setNext(try sound(seconds: 20), id: two, volume: 0.25)
        // Not when it is prepared.
        #expect(abs(engine.volume - 0.5) < 0.01)
        engine.play()
        try await eventually { events.contains(.started(two)) }
        #expect(abs(engine.volume - 0.25) < 0.01)
        engine.setVolume(1, of: two)
        #expect(abs(engine.volume - 1) < 0.01)
    }

    @Test func startsInTheMiddle() async throws {
        engine.load(try sound(seconds: 20), id: one, at: 12)
        engine.play()
        try await eventually { events == [.playing] && engine.position > 12 }
        #expect(engine.position < 15 && engine.duration == 20)
        engine.seek(to: 5)
        try await eventually { engine.position > 5 && engine.position < 8 }
    }

    @Test func aReplacedNextSongNeverPlays() async throws {
        engine.load(try sound(seconds: 1), id: one, at: 0)
        engine.setNext(try sound(seconds: 1), id: UUID())
        engine.setNext(try sound(seconds: 1), id: two)
        engine.play()
        try await eventually { events.contains(.started(two)) }
        engine.setNext(nil, id: nil)
        try await eventually { events.last == .finished(two) }
    }

    @Test func reportsAFileThatCannotBePlayed() async throws {
        let bad = folder.appending(path: "bad.mp3")
        try Data("not music".utf8).write(to: bad)
        engine.load(AVURLAsset(url: bad), id: one, at: 0)
        engine.play()
        try await eventually { events.contains(.failed(one)) }
        // The player is still usable.
        engine.load(try sound(seconds: 1), id: two, at: 0)
        engine.play()
        try await eventually { events.contains(.finished(two)) }
    }

    @Test func stoppedMeansSilent() async throws {
        engine.load(try sound(seconds: 1), id: one, at: 0)
        engine.play()
        try await eventually { events == [.playing] }
        engine.stop()
        events = []
        try await Task.sleep(for: .milliseconds(1200))
        #expect(events.isEmpty)
    }
}
