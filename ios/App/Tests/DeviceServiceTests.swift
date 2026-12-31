import Foundation
import Observation
import SoulbeetCore
import Testing

@testable import Soulbeet

extension FfiPlaybackSnapshot {
    static func fake(
        _ ids: [String], at index: Int = 0, seconds: Double = 0, isPlaying: Bool = false, shuffled: Bool = false,
        heardAt date: Date = .now
    ) -> FfiPlaybackSnapshot {
        var music = playbackReport(
            queue: PlayQueue(arriving: ids, at: index, shuffled: false, repeatMode: .off),
            songs: Dictionary(ids.map { ($0, .fake($0)) }) { first, _ in first }, position: seconds, duration: 200,
            isPlaying: isPlaying, volume: 1, play: nil, receipt: nil, now: date)
        // Like the website: the order before shuffling.
        music.shuffle = shuffled
        return music
    }
}

extension FfiConnectDevice {
    static func fake(_ id: String, name: String? = nil, music: FfiPlaybackSnapshot? = nil) -> FfiConnectDevice {
        FfiConnectDevice(
            deviceId: id, name: name ?? id.capitalized, platform: .web, isActive: false, lastSeenUnix: 0, snapshot: music)
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct DeviceServiceTests {
    private let bench: PlayerBench
    private let devices: DeviceService
    private let me = FfiConnectDevice.fake("me", name: "iPhone")
    private let kitchen = FfiConnectDevice.fake("kitchen")
    private var core: FakeCore { bench.core }
    private var player: PlayerService { bench.player }

    init() async throws {
        bench = try await PlayerBench()
        devices = DeviceService(
            session: bench.session, sync: bench.sync, player: bench.player, reporter: bench.reporter,
            connection: bench.connection, ownID: "me", reportDelay: .milliseconds(40), interval: .milliseconds(120),
            linger: .milliseconds(150))
    }

    private func count(_ line: String) -> Int { core.journal.all.filter { $0 == line }.count }
    private func quiet() async throws { try await Task.sleep(for: .milliseconds(100)) }

    private func connect() async throws {
        devices.screenChanged(isOnScreen: true)
        try await bench.eventually { count("link 30") == 1 }
        core.hear([me, kitchen])
        try await bench.eventually { devices.reach == .connected }
    }

    // MARK: Connection

    @Test func connectsOnScreen() async throws {
        #expect(count("link 30") == 0)
        try await connect()
        #expect(devices.devices.map(\.deviceId) == ["kitchen"] && devices.name(of: "kitchen") == "Kitchen")
        devices.screenChanged(isOnScreen: false)
        try await bench.eventually { count("unlink") == 1 }
        #expect(devices.devices.isEmpty)
    }

    @Test func staysWhilePlayingAndForAMomentAfter() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        devices.screenChanged(isOnScreen: false)
        try await quiet()
        #expect(count("unlink") == 0)
        core.hear(.pause)
        try await bench.eventually { player.state == .paused && core.answers.reports.last?.isPlaying == false }
        #expect(count("unlink") == 0)
        core.hear(.play)
        try await bench.eventually { player.state == .playing }
        try await Task.sleep(for: .milliseconds(250))
        #expect(count("unlink") == 0)
        core.hear(.pause)
        try await bench.eventually { count("unlink") == 1 }
    }

    @Test func controllingKeepsTheConnectionInTheBackground() async throws {
        try await connect()
        devices.isControlling = true
        devices.screenChanged(isOnScreen: false)
        try await Task.sleep(for: .milliseconds(300))
        #expect(count("unlink") == 0)
        devices.isControlling = false
        try await bench.eventually { count("unlink") == 1 }
    }

    /// Somebody pressed Play on the Lock Screen after a long pause.
    @Test func aPressConnectsForAMoment() async throws {
        try await connect()
        devices.screenChanged(isOnScreen: false)
        try await bench.eventually { count("unlink") == 1 }
        devices.wake()
        try await bench.eventually { count("link 30") == 2 }
        try await bench.eventually { count("unlink") == 2 }
    }

    @Test func offlineOnlyAsksNothing() async throws {
        bench.connection.settings.isOfflineOnly = true
        devices.screenChanged(isOnScreen: true)
        await player.play(bench.songs, at: 0, shuffled: false)
        try await quiet()
        #expect(devices.reach == .offlineOnly && !core.journal.all.contains { $0.hasPrefix("link") || $0.hasPrefix("report") })
        bench.connection.settings.isOfflineOnly = false
        try await bench.eventually { count("link 30") == 1 }
        bench.connection.settings.isOfflineOnly = true
        try await bench.eventually { count("unlink") == 1 && devices.reach == .offlineOnly }
    }

    @Test func aBrokenConnectionLeavesTheMusicAlone() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        core.hear([], connected: false)
        try await bench.eventually { devices.reach == .connecting && devices.devices.isEmpty }
        core.hear([me, kitchen])
        try await bench.eventually { devices.reach == .connected }
        try await quiet()
        #expect(player.state == .playing && player.currentSong?.id == "a" && bench.engine.loaded == ["a/original"])
        #expect(count("link 30") == 1)
    }

    @Test(arguments: [404, 200]) func anOldServerIsNamed(status: UInt16) async throws {
        core.answers.linkErrors = [.ServerHttp(status: status, body: "secret")]
        devices.screenChanged(isOnScreen: true)
        try await bench.eventually { devices.reach == .failed("Your server does not offer this yet.") }
    }

    @Test func triesAgainWhenAsked() async throws {
        core.answers.linkErrors = [.WebSocket(detail: "secret")]
        devices.screenChanged(isOnScreen: true)
        try await bench.eventually { devices.reach == .failed("The live connection failed.") }
        devices.retry()
        try await bench.eventually { count("link 30") == 2 && devices.reach == .connecting }
    }

    /// The session may have been renewed in this moment. The sync knows whether it has really ended.
    @Test func aRefusalIsCheckedBeforeAnybodyIsSignedOut() async throws {
        core.answers.linkErrors = [.ServerHttp(status: 401, body: "")]
        devices.screenChanged(isOnScreen: true)
        try await bench.eventually { count("link 30") == 2 }
        #expect(count("sync") >= 1 && devices.reach == .connecting)
        if case .signedIn = bench.session.state {} else { Issue.record("signed out") }
    }

    @Test func anotherAccountSeesNothingOfTheFirst() async throws {
        try await connect()
        await devices.close()
        #expect(devices.devices.isEmpty && devices.known.isEmpty && devices.activeID == nil && count("unlink") == 1)
    }

    // MARK: Reports

    @Test func reportsAtOnceWhenConnected() async throws {
        try await connect()
        try await bench.eventually { count("report - false") == 1 }
    }

    @Test func manyChangesMakeOneReport() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        player.pause()
        try await quiet()
        let before = core.answers.reports.count
        player.seek(to: 10)
        player.seek(to: 20)
        player.setShuffled(true)
        player.setRepeatMode(.all)
        player.seek(to: 30)
        try await quiet()
        let new = core.answers.reports.dropFirst(before)
        #expect(new.count == 1 && new.last?.positionMs == 30_000 && new.last?.shuffle == true && new.last?.repeatMode == .all)
    }

    @Test func reportsRegularlyWhilePlaying() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        try await quiet()
        let before = core.answers.reports.count
        try await bench.eventually { core.answers.reports.count >= before + 2 }
        player.pause()
        try await quiet()
        let paused = core.answers.reports.count
        try await Task.sleep(for: .milliseconds(300))
        #expect(core.answers.reports.count == paused)
    }

    // MARK: Commands

    @Test func obeysTheSimpleCommands() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        core.hear(.pause)
        try await bench.eventually { player.state == .paused }
        core.hear(.togglePlay)
        try await bench.eventually { player.state == .playing }
        core.hear(.next)
        try await bench.eventually { player.currentSong?.id == "b" }
        core.hear(.previous)
        try await bench.eventually { player.currentSong?.id == "a" }
        core.hear(.seek(positionMs: 42_000))
        try await bench.eventually { player.position == 42 }
        core.hear(.jumpToQueueIndex(index: 3))
        try await bench.eventually { player.currentSong?.id == "d" }
        core.hear(.setRepeat(mode: .one))
        core.hear(.setShuffle(enabled: true))
        try await bench.eventually { player.queue.repeatMode == .one && player.queue.isShuffled }
    }

    @Test func aPlaceOutsideTheQueueDoesNothing() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        core.hear(.jumpToQueueIndex(index: 99))
        core.hear(.removeFromQueue(index: 99, songId: nil))
        try await quiet()
        #expect(player.currentSong?.id == "a" && player.queue.entries.count == 5)
    }

    @Test func removesTheSongThatIsMeant() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        // The queue moved on by one since the other device looked.
        core.hear(.removeFromQueue(index: 2, songId: "d"))
        try await bench.eventually { player.queue.entries.map(\.songID) == ["a", "b", "c", "e"] }
    }

    @Test func ignoresVolumeAndEndlessButAnswers() async throws {
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        player.pause()
        try await quiet()
        let before = core.answers.reports.count
        core.hear(.setVolume(volume: 0))
        core.hear(.setEndless(enabled: true))
        try await bench.eventually { core.answers.reports.count > before }
        #expect(player.state == .paused && core.answers.reports.last?.endless == false)
    }

    // MARK: Members

    private func startSharedPlayback() async throws {
        try await connect()
        core.hear([me, kitchen], active: "me")
        await player.play(bench.songs, at: 0, shuffled: false)
        try await bench.eventually { devices.activeID == "me" && core.answers.memberVolume == false }
    }

    private func member(_ action: FfiMemberAction, song: String = "a", index: UInt64 = 0, playing: Bool = true) {
        core.hearMember(FfiMemberCommand(songId: song, queueIndex: index, playing: playing, action: action))
    }

    @Test func memberCommandsControlOnlyThisSongWithoutSystemVolume() async throws {
        try await startSharedPlayback()
        member(.pause)
        try await bench.eventually { player.state == .paused }
        member(.next, playing: false)
        member(.seek(positionMs: 42_000), playing: false)
        try await bench.eventually { player.position == 42 }
        #expect(player.state == .paused && player.currentSong?.id == "a")
        member(.play, playing: false)
        try await bench.eventually { player.state == .playing }
        member(.next)
        try await bench.eventually { player.state == .playing && player.currentSong?.id == "b" }
        member(.pause)
        member(.next, song: "b", index: 0)
        member(.seek(positionMs: 500_000), song: "b", index: 1)
        try await quiet()
        #expect(player.state == .playing && player.currentSong?.id == "b" && player.position == 0)
        #expect(core.answers.commands.isEmpty && core.answers.moved.isEmpty)
        #expect(core.answers.memberVolume == false)
    }

    @Test func blockedOutputAndInactiveDevicesRejectStaleCommands() async throws {
        try await startSharedPlayback()
        let blocked = Choice()
        devices.blockMembers { blocked.isOn }
        member(.pause)
        try await quiet()
        #expect(player.isActive)
        blocked.isOn = false
        core.hear([me, kitchen], active: "kitchen")
        member(.pause)
        try await quiet()
        #expect(player.isActive)
        core.hear([me, kitchen], active: "me")
        devices.isControlling = true
        member(.pause)
        try await quiet()
        #expect(player.isActive)
        devices.isControlling = false
        bench.connection.update(isOnline: false, isLimited: false)
        member(.pause)
        try await quiet()
        #expect(player.isActive)
    }

    @Test func aSystemInterruptionCannotBeResumedByAMember() async throws {
        try await startSharedPlayback()
        bench.engine.onEvent?(.paused)
        try await bench.eventually { player.wasStoppedBySystem && core.answers.memberVolume == nil }
        member(.play, playing: false)
        try await quiet()
        #expect(player.state == .paused)
    }

    @Test func unpluggingAfterPausingAlsoWithdrawsMemberAccess() async throws {
        try await startSharedPlayback()
        player.pause()
        try await bench.eventually { core.answers.reports.last?.isPlaying == false && core.answers.memberVolume == false }
        player.pauseForSystem()
        try await bench.eventually { core.answers.memberVolume == nil }
        member(.play, playing: false)
        try await quiet()
        #expect(player.state == .paused)
        player.resume()
        try await bench.eventually { player.state == .playing && core.answers.memberVolume == false }
    }

    /// With what the app connects.
    private func previews() -> (clips: Clips, output: FakeClipOutput) {
        let (output, session) = (FakeClipOutput(), bench.session)
        let clips = Clips(player: player, connection: bench.connection, output: output, offers: { true }) { session.core }
        devices.isPreviewHeard = { [weak clips] in clips?.isHeard ?? false }
        return (clips, output)
    }

    private func hear(_ previews: (clips: Clips, output: FakeClipOutput), attempt: UInt64 = 1) {
        previews.clips.press("x", FakeClip())
        previews.output.onReport(attempt, .ready)
        previews.output.onReport(attempt, .sounding)
    }

    @Test func noMemberTouchesTheMusicWhileItWaitsForAPreview() async throws {
        try await startSharedPlayback()
        let previews = previews()
        hear(previews)
        try await bench.eventually { core.answers.memberVolume == nil }
        #expect(core.answers.reports.last?.isPlaying == false && core.answers.reports.last?.songId == "a")
        member(.play, playing: false)
        member(.next)
        member(.seek(positionMs: 42_000), playing: false)
        try await quiet()
        #expect(player.isHeld && player.position == 0 && player.currentSong?.id == "a" && previews.clips.live != nil)
        previews.output.onReport(1, .ended)
        try await bench.eventually { player.state == .playing && core.answers.memberVolume == false }
        #expect(core.answers.reports.compactMap(\.songId).allSatisfy { $0 == "a" })
        member(.pause)
        try await bench.eventually { player.state == .paused }
    }

    @Test func aMemberCanPauseTheMusicBeforeThePreviewIsHeard() async throws {
        try await startSharedPlayback()
        let previews = previews()
        previews.clips.press("x", FakeClip())
        member(.pause)
        try await bench.eventually { player.state == .paused }
        #expect(previews.clips.live == nil && previews.output.told.contains("stop 1"))
        member(.play, playing: false)
        try await bench.eventually { player.state == .playing }
    }

    @Test func aMemberCannotEndAPreviewWithMusicThatWasPausedBefore() async throws {
        try await startSharedPlayback()
        player.pause()
        try await bench.eventually { core.answers.reports.last?.isPlaying == false && core.answers.memberVolume == false }
        let previews = previews()
        hear(previews)
        member(.play, playing: false)
        member(.seek(positionMs: 42_000), playing: false)
        try await quiet()
        #expect(player.state == .paused && player.position == 0 && previews.clips.isHeard)
        previews.output.onReport(1, .ended)
        member(.play, playing: false)
        try await bench.eventually { player.state == .playing }
    }

    @Test func musicThatAnotherDeviceStopsDuringAPreviewStaysSilent() async throws {
        try await startSharedPlayback()
        let previews = previews()
        hear(previews)
        core.hear(.pause)
        try await bench.eventually { previews.clips.live == nil }
        try await quiet()
        #expect(player.state == .paused && !bench.engine.isPlaying)
        // The listener's own devices may let it go on, and then the preview is silent first.
        hear(previews, attempt: 2)
        core.hear(.play)
        try await bench.eventually { player.state == .playing }
        #expect(previews.clips.live == nil && previews.output.told.contains("stop 2"))
    }

    @Test func noMemberPlaybackForAnIncomingQueueOrAfterTheLastSong() async throws {
        try await startSharedPlayback()
        let arriving = ArrivingMusic(devices: devices, player: player, reporter: bench.reporter) { core }
        core.answers.holdsLookups = true
        defer { core.answers.holdsLookups = false }
        core.hear(.loadQueue(songIds: ["x"], startIndex: 0, startPositionMs: 0, autoplay: true))
        try await bench.eventually { count("look up x") == 1 && core.answers.memberVolume == nil }
        member(.next)
        try await quiet()
        #expect(player.currentSong?.id == "a")
        arriving.musicChosen()
        core.answers.holdsLookups = false
        try await bench.eventually { core.answers.memberVolume == false }
        await player.play([bench.songs[0]], at: 0, shuffled: false)
        bench.engine.finish()
        try await bench.eventually { player.state == .paused && core.answers.memberVolume == nil }
        member(.play, playing: false)
        try await quiet()
        #expect(player.state == .paused)
    }

    // MARK: Names

    @Test func twoKitchensGetNumbers() async throws {
        try await connect()
        core.hear([me, .fake("second", name: "Kitchen"), kitchen])
        try await bench.eventually { devices.devices.count == 2 }
        #expect(devices.name(of: "kitchen") == "Kitchen" && devices.name(of: "second") == "Kitchen (2)")
        #expect(devices.devices.map(\.deviceId) == ["kitchen", "second"])
    }

    @Test func aNewNameIsTrimmedSentAndKept() async throws {
        try await connect()
        try devices.rename("  Den ")
        try await bench.eventually { count("name Den") == 1 }
        #expect(devices.ownName == "Den" && bench.connection.settings.deviceName == "Den")
        #expect(throws: DeviceService.NameError.empty) { try devices.rename("   ") }
        #expect(devices.ownName == "Den")
        try devices.rename(String(repeating: "x", count: 200))
        #expect(devices.ownName.count == 128)
    }

    /// The core still has the name from when the library was opened.
    @Test func aNameFromBeforeTheConnectionIsSentLater() async throws {
        try devices.rename("Den")
        try await connect()
        try await bench.eventually { count("name Den") == 1 }
        core.hear([me, kitchen])
        try await quiet()
        #expect(count("name Den") == 1)
    }

    @Test func anotherDeviceCanSwitchEndless() async throws {
        let choice = Choice()
        player.isEndlessOn = { choice.isOn }
        player.switchEndless = { choice.isOn = $0 }
        try await connect()
        await player.play(bench.songs, at: 0, shuffled: false)
        try await bench.eventually { core.answers.reports.last?.endless == true }
        core.hear(.setEndless(enabled: false))
        try await bench.eventually { !choice.isOn && core.answers.reports.last?.endless == false }
    }

    @MainActor @Observable
    final class Choice { var isOn = true }

    // MARK: Sending

    @Test func commandsGoOneAfterTheOther() async throws {
        try await connect()
        let sent = [FfiConnectCommand.next, .pause, .seek(positionMs: 5)].map { devices.send($0, to: "kitchen") }
        for task in sent { #expect(await task.value) }
        #expect(core.journal.all.filter { $0.hasPrefix("to kitchen") }.count == 3)
        #expect(core.answers.commands.map { "\($0)" } == ["next", "pause", "seek(positionMs: 5)"])
        core.answers.cannotSend = true
        #expect(await devices.send(.play, to: "kitchen").value == false)
    }
}
