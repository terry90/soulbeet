import AVFoundation
import MediaPlayer
import SoulbeetCore
import Testing
import UIKit

@testable import Soulbeet

struct SystemControlsTests {
    private func interruption(_ type: AVAudioSession.InterruptionType, resume: Bool? = nil) -> [AnyHashable: Any] {
        var info: [AnyHashable: Any] = [AVAudioSessionInterruptionTypeKey: type.rawValue]
        if let resume {
            info[AVAudioSessionInterruptionOptionKey] =
                resume ? AVAudioSession.InterruptionOptions.shouldResume.rawValue : UInt(0)
        }
        return info
    }

    @Test func aCallPauses() {
        #expect(interruptionAction(interruption(.began), wasPlaying: true) == .pause)
    }

    @Test func itsEndResumesOnlyWhatPlayedAndOnlyIfAllowed() {
        #expect(interruptionAction(interruption(.ended, resume: true), wasPlaying: true) == .resume)
        #expect(interruptionAction(interruption(.ended, resume: true), wasPlaying: false) == .nothing)
        #expect(interruptionAction(interruption(.ended, resume: false), wasPlaying: true) == .nothing)
        #expect(interruptionAction(interruption(.ended), wasPlaying: true) == .nothing)
        #expect(interruptionAction([:], wasPlaying: true) == .nothing)
    }

    @Test func onlyLosingTheHeadphonesPauses() {
        func info(_ reason: AVAudioSession.RouteChangeReason) -> [AnyHashable: Any] {
            [AVAudioSessionRouteChangeReasonKey: reason.rawValue]
        }
        #expect(pausesForRouteChange(info(.oldDeviceUnavailable)))
        #expect(!pausesForRouteChange(info(.newDeviceAvailable)) && !pausesForRouteChange(info(.categoryChange)))
        #expect(!pausesForRouteChange([:]))
    }

    @Test func tellsIOSWhatPlays() {
        let info = nowPlayingInfo(.fake("a"), duration: 200, position: 42, isPlaying: true)
        #expect(info[MPMediaItemPropertyTitle] as? String == "Song a")
        #expect(info[MPMediaItemPropertyArtist] as? String == "Artist")
        #expect(info[MPMediaItemPropertyAlbumTitle] as? String == "Album")
        #expect(info[MPMediaItemPropertyPlaybackDuration] as? Double == 200)
        #expect(info[MPNowPlayingInfoPropertyElapsedPlaybackTime] as? Double == 42)
        #expect(info[MPNowPlayingInfoPropertyPlaybackRate] as? Double == 1)
        let waiting = nowPlayingInfo(.fake("a"), duration: 200, position: 42, isPlaying: false)
        #expect(waiting[MPNowPlayingInfoPropertyPlaybackRate] as? Double == 0)
    }

    /// iOS asks for it on its own thread. Tied to the main actor, this would crash.
    @Test func artworkWorksOnAnyThread() async {
        let image = UIGraphicsImageRenderer(size: CGSize(width: 10, height: 10)).image { _ in }
        let artwork = await MainActor.run { UncheckedArtwork(value: lockScreenArtwork(image)) }
        let size = await Task.detached { artwork.value.image(at: CGSize(width: 10, height: 10))?.size }.value
        #expect(size == CGSize(width: 10, height: 10))
    }

    @MainActor @Test func resumesAfterACallThatStoppedThePlayerFirst() async throws {
        let bench = try await PlayerBench()
        let controls = SystemControls(player: bench.player, artwork: ArtworkStore { nil })
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        bench.engine.onEvent?(.paused)
        #expect(bench.player.state == .paused)
        controls.interrupted(interruption(.began))
        #expect(!bench.player.canShareSong)
        controls.interrupted(interruption(.ended, resume: true))
        #expect(bench.player.state == .playing)
    }

    @MainActor @Test func staysPausedAfterACallWhenItWasPausedBefore() async throws {
        let bench = try await PlayerBench()
        let controls = SystemControls(player: bench.player, artwork: ArtworkStore { nil })
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        bench.player.togglePlay()
        #expect(bench.player.canShareSong)
        controls.interrupted(interruption(.began))
        controls.interrupted(interruption(.ended, resume: true))
        #expect(bench.player.state == .paused && !bench.player.canShareSong)
    }

    /// Without the preview, the music would go on too. Either of them can hear of the call first.
    @MainActor @Test(arguments: [true, false]) func musicThatWaitedForAPreviewGoesOnAfterACall(previewIsFirst: Bool) async throws {
        let bench = try await PlayerBench()
        let (output, session) = (FakeClipOutput(), bench.session)
        let clips = Clips(player: bench.player, connection: bench.connection, output: output, offers: { true }) { session.core }
        let controls = SystemControls(player: bench.player, artwork: ArtworkStore { nil })
        await bench.player.play(bench.songs, at: 0, shuffled: false)
        clips.press("x", FakeClip())
        output.onReport(1, .ready)
        output.onReport(1, .sounding)
        #expect(bench.player.isHeld)
        if previewIsFirst { output.onReport(1, .interrupted) }
        controls.interrupted(interruption(.began))
        output.onReport(1, .interrupted)
        #expect(bench.player.state == .paused && clips.live == nil && !bench.player.canShareSong)
        controls.interrupted(interruption(.ended, resume: true))
        #expect(bench.player.state == .playing)
    }

    // MARK: Music on another device

    @MainActor private final class Told {
        var all: [[String: Any]?] = []
        var title: String? { all.last??[MPMediaItemPropertyTitle] as? String }
        var place: Double? { all.last??[MPNowPlayingInfoPropertyElapsedPlaybackTime] as? Double }
        var rate: Double? { all.last??[MPNowPlayingInfoPropertyPlaybackRate] as? Double }
    }

    /// The kitchen plays "b", and this iPhone, which has "a", controls it.
    @MainActor private func controlled() async throws -> (all: DeviceBench, controls: SystemControls, told: Told) {
        let all = try await DeviceBench()
        await all.player.play(all.bench.songs, at: 0, shuffled: false)
        let told = Told()
        let (player, remote) = (all.player, all.remote)
        let controls = SystemControls(
            player: player, artwork: ArtworkStore { nil },
            shown: { () -> any ShownPlayer in if remote.device == nil { player } else { remote } },
            clock: { all.clock }, publish: { told.all.append($0) })
        let music = FfiPlaybackSnapshot.fake(["a", "b", "c", "d"], at: 1, seconds: 60, isPlaying: true)
        all.hear([.fake("kitchen", music: music)], active: "kitchen")
        try await all.eventually { all.devices.devices.first?.snapshot != nil }
        remote.control("kitchen")
        try await all.eventually { told.title == "Song b" }
        return (all, controls, told)
    }

    @MainActor @Test func showsTheControlledDevicesSong() async throws {
        let (all, controls, told) = try await controlled()
        try await all.eventually { told.rate == 1 }
        #expect(abs((told.place ?? 0) - 60) < 2 && told.title == "Song b")
        all.remote.stopControlling()
        try await all.eventually { told.title == "Song a" }
        #expect(told.rate == 0)
        withExtendedLifetime(controls) {}
    }

    @MainActor @Test func pressesReachTheControlledDevice() async throws {
        let (all, controls, _) = try await controlled()
        controls.press(.pause)
        controls.press(.next)
        controls.press(.seek(30))
        try await all.eventually { all.core.answers.commands.count == 3 }
        let sent = all.core.answers.commands.map { "\($0)" }
        #expect(sent[0] == "pause" && sent[1] == "next" && sent[2].contains("30"))
        #expect(all.remote.device != nil && all.player.currentSong?.id == "a" && all.player.state == .paused)
    }

    @MainActor @Test func playTwiceDoesNotPause() async throws {
        let (all, controls, _) = try await controlled()
        controls.press(.play)
        try await all.quiet()
        #expect(all.core.answers.commands.isEmpty && all.remote.state == .playing)
    }

    @MainActor @Test func onlyAJumpIsNews() async throws {
        let (all, controls, told) = try await controlled()
        try await all.quiet()
        let count = told.all.count
        all.clock += 5000
        // The place moves twice a second.
        try await Task.sleep(for: .milliseconds(1200))
        #expect(told.all.count == count)
        all.core.hear(.fake(["a", "b", "c", "d"], at: 1, seconds: 120, isPlaying: true))
        try await all.eventually { abs((told.place ?? 0) - 120) < 2 }
        withExtendedLifetime(controls) {}
    }
}

private struct UncheckedArtwork: @unchecked Sendable { let value: MPMediaItemArtwork }
