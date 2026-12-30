import AVFoundation
import MediaPlayer
import SoulbeetCore
import Testing

@testable import Soulbeet

/// The real player, with short silent files.
@MainActor
@Suite(.serialized, .timeLimit(.minutes(1)))
final class ClipPlayerTests {
    private let player = ClipPlayer()
    private var reports: [String] = []
    private let folder = URL.temporaryDirectory.appending(path: "ClipPlayerTests-\(UUID().uuidString)")

    init() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        player.onReport = { [weak self] in self?.reports.append("\($1) \($0)") }
    }

    isolated deinit {
        for attempt in 1...3 { player.stop(UInt64(attempt)) }
        player.close()
        try? FileManager.default.removeItem(at: folder)
    }

    private func sound(seconds: Double) throws -> URL {
        let url = folder.appending(path: "\(UUID().uuidString).wav")
        let file = try AVAudioFile(
            forWriting: url,
            settings: [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 44_100, AVNumberOfChannelsKey: 1])
        let frames = AVAudioFrameCount(seconds * 44_100)
        let buffer = try #require(AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames))
        buffer.frameLength = frames
        try file.write(from: buffer)
        return url
    }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<800 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(reports)", sourceLocation: line)
    }

    @Test func isReadyInSilenceThenSoundsAndEnds() async throws {
        player.load(try sound(seconds: 1), attempt: 1)
        try await eventually { reports == ["ready 1"] }
        try await Task.sleep(for: .milliseconds(300))
        #expect(reports == ["ready 1"])
        #expect(player.open())
        player.play(1)
        try await eventually { reports == ["ready 1", "sounding 1", "ended 1"] }
        #expect(MPNowPlayingInfoCenter.default().nowPlayingInfo == nil)
    }

    @Test func whatWasStoppedSaysNothingMore() async throws {
        player.load(try sound(seconds: 20), attempt: 1)
        player.stop(1)
        player.load(try sound(seconds: 20), attempt: 2)
        // It belongs to the one before.
        player.stop(1)
        player.play(1)
        try await eventually { reports == ["ready 2"] }
        #expect(player.open())
        player.play(2)
        try await eventually { reports.last == "sounding 2" }
        player.stop(2)
        try await Task.sleep(for: .milliseconds(300))
        #expect(reports == ["ready 2", "sounding 2"])
    }

    @Test func aClipThatIsNotThereFails() async throws {
        player.load(folder.appending(path: "gone.wav"), attempt: 1)
        try await eventually { reports.first == "failed 1" }
    }

    @Test func aCallInterruptsIt() async throws {
        player.load(try sound(seconds: 20), attempt: 1)
        try await eventually { reports == ["ready 1"] }
        NotificationCenter.default.post(
            name: AVAudioSession.interruptionNotification, object: nil,
            userInfo: [AVAudioSessionInterruptionTypeKey: AVAudioSession.InterruptionType.began.rawValue])
        try await eventually { reports.last == "interrupted 1" }
    }
}
