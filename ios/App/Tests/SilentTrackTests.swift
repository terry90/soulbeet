import AVFoundation
import Testing

@testable import Soulbeet

@MainActor
final class FakeSilence: Silence {
    private(set) var calls: [String] = []
    private(set) var isPlaying = false
    var isRefused = false
    var onReset: () -> Void = {}

    func play() -> Bool {
        calls.append("play")
        isPlaying = !isRefused
        return isPlaying
    }
    func pause() {
        calls.append("pause")
        isPlaying = false
    }
    func end(keepsSession: Bool) {
        calls.append(keepsSession ? "end, keeps the session" : "end")
        isPlaying = false
    }
    /// As iOS does it, without a call.
    func breakDown() { isPlaying = false }
}

@MainActor
struct SilentTrackTests {
    private let silence = FakeSilence()

    private func info(_ type: AVAudioSession.InterruptionType, resume: Bool = false) -> [AnyHashable: Any] {
        [
            AVAudioSessionInterruptionTypeKey: type.rawValue,
            AVAudioSessionInterruptionOptionKey: resume ? AVAudioSession.InterruptionOptions.shouldResume.rawValue : UInt(0),
        ]
    }

    @Test func playsOnlyWhileMusicPlaysElsewhere() {
        let track = SilentTrack(silence: silence)
        track.set(.playing)
        track.set(.playing)
        #expect(track.isPlaying && track.ownsSession && silence.calls == ["play"])
        track.set(.paused)
        #expect(!track.isPlaying && track.ownsSession && silence.calls == ["play", "pause"])
        track.set(.playing)
        track.set(.none)
        #expect(!track.isPlaying && !track.ownsSession && silence.calls == ["play", "pause", "play", "end"])
    }

    @Test func leavesTheSessionToMusicOnTheIPhone() {
        let track = SilentTrack(silence: silence, isPlayingHere: { true })
        track.set(.playing)
        track.set(.none)
        #expect(silence.calls == ["play", "end, keeps the session"])
    }

    @Test func aPausedSpeakerStartsNothing() {
        let track = SilentTrack(silence: silence)
        track.set(.paused)
        track.cameToFront()
        track.set(.none)
        #expect(silence.calls.isEmpty && !track.ownsSession)
    }

    @Test func comesBackAfterACall() {
        let track = SilentTrack(silence: silence)
        track.set(.playing)
        track.interrupted(info(.began))
        #expect(!track.isPlaying && !track.ownsSession)
        track.interrupted(info(.ended, resume: true))
        #expect(track.isPlaying && silence.calls == ["play", "play"])
    }

    /// Another app may still want the sound.
    @Test func waitsUntilItMayComeBack() {
        let track = SilentTrack(silence: silence)
        track.set(.playing)
        track.interrupted(info(.began))
        track.interrupted(info(.ended))
        #expect(!track.isPlaying)
        track.cameToFront()
        #expect(track.isPlaying)
        track.interrupted(info(.began))
        track.set(.paused)
        track.interrupted(info(.ended, resume: true))
        track.cameToFront()
        #expect(!track.isPlaying && silence.calls == ["play", "play"])
    }

    @Test func failingToStartIsTriedAgainInFront() {
        silence.isRefused = true
        let track = SilentTrack(silence: silence)
        track.set(.playing)
        #expect(!track.isPlaying && !track.ownsSession)
        silence.isRefused = false
        track.cameToFront()
        #expect(track.isPlaying)
    }

    /// Unplugged headphones and a restart of iOS's sound can stop it without a word.
    @Test func startsAgainWhenIOSStoppedIt() {
        let track = SilentTrack(silence: silence)
        track.set(.playing)
        track.look()
        #expect(silence.calls == ["play"])
        silence.breakDown()
        track.look()
        #expect(track.isPlaying && silence.calls == ["play", "play"])
        silence.breakDown()
        silence.onReset()
        #expect(track.isPlaying && silence.calls == ["play", "play", "play"])
    }

    @Test func theAppPlaysItOnlyWhileTheMusicIsElsewhere() async throws {
        let stage = try await Stage(look: .classic)
        let (services, silence) = (stage.services, stage.silence)
        await services.player.play(stage.core.answers.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(100))
        #expect(silence.calls.isEmpty)
        func eventually(_ condition: () -> Bool) async throws {
            for _ in 0..<200 where !condition() { try await Task.sleep(for: .milliseconds(5)) }
            #expect(condition(), "\(silence.calls)")
        }
        let there = FakeEngine()
        services.player.setEngine(there, isElsewhere: true)
        try await eventually { silence.calls == ["play"] }
        #expect(stage.phone.isSessionTaken())
        services.player.pause()
        try await eventually { silence.calls == ["play", "pause"] }
        services.player.resume()
        try await eventually { silence.calls == ["play", "pause", "play"] }
        services.player.playHere()
        try await eventually { silence.calls.count == 4 }
        #expect(silence.calls.last?.hasPrefix("end") == true && !stage.phone.isSessionTaken())
    }

    /// The real one, in the simulator.
    @Test func theRealSilencePlaysAsMusic() {
        let real = SystemSilence()
        #expect(real.play() && real.isPlaying)
        #expect(AVAudioSession.sharedInstance().category == .playback)
        #expect(!AVAudioSession.sharedInstance().categoryOptions.contains(.mixWithOthers))
        let volume = SystemVolume()
        volume.isSessionTaken = { true }
        volume.start()
        #expect(AVAudioSession.sharedInstance().category == .playback && real.isPlaying)
        volume.stop()
        real.pause()
        #expect(!real.isPlaying)
        real.end(keepsSession: false)
    }
}
