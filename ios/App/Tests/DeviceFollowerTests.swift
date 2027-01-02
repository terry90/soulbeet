import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct DeviceFollowerTests {
    private final class Sound { var isTaken = false }

    private let all: DeviceBench
    private let follower: DeviceFollower
    private let sound = Sound()
    private var player: PlayerService { all.player }
    private var remote: RemotePlayer { all.remote }
    private var settings: AppSettings { all.bench.connection.settings }

    init() async throws {
        all = try await DeviceBench()
        follower = DeviceFollower(
            devices: all.devices, remote: all.remote, mover: all.mover, player: all.player, settings: all.bench.connection.settings,
            isTaken: { [sound] in sound.isTaken })
        follower.isOnScreen = true
        settings.followsDevices = true
    }

    private func music(_ isPlaying: Bool = true) -> FfiPlaybackSnapshot { .fake(["a", "b"], at: 1, seconds: 60, isPlaying: isPlaying) }
    private func kitchen(plays: Bool = true) { all.hear([.fake("kitchen", music: music(plays)), .fake("office")], active: "kitchen") }
    private func office(plays: Bool = true, settled: Bool? = nil) {
        var held = music(plays)
        held.receipt = settled.map { FfiMoveReceipt(moveId: "m1", settled: $0) }
        all.hear([.fake("kitchen", music: music(false)), .fake("office", music: held)], active: "office")
    }
    private func isControlled(_ id: String?) async throws { try await all.eventually { remote.device?.deviceId == id } }
    private func staysAt(_ id: String?) async throws {
        try await all.quiet()
        #expect(remote.device?.deviceId == id)
    }

    /// The own queue waits where it was.
    @Test func takesUpTheDeviceThatPlays() async throws {
        await player.play(all.bench.songs, at: 2, shuffled: false)
        try await all.eventually { player.state == .playing }
        player.pause()
        kitchen()
        try await isControlled("kitchen")
        #expect(remote.currentSong?.id == "b" && remote.isActive && player.state == .paused && player.currentSong?.id == "c")
        try await all.quiet()
        #expect(all.core.answers.commands.isEmpty)
    }

    @Test func leavesEverythingAloneWhenItIsOff() async throws {
        settings.followsDevices = false
        kitchen()
        try await staysAt(nil)
    }

    @Test func aPausedDeviceIsNotTakenUp() async throws {
        kitchen(plays: false)
        try await staysAt(nil)
        kitchen()
        try await isControlled("kitchen")
    }

    @Test func musicHereGoesOn() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await all.eventually { player.state == .playing }
        kitchen()
        try await staysAt(nil)
        #expect(player.state == .playing)
    }

    /// The controls on the Lock Screen need the sound of the iPhone for themselves.
    @Test func aPodcastGoesOn() async throws {
        sound.isTaken = true
        kitchen()
        try await staysAt(nil)
        sound.isTaken = false
        kitchen()
        try await isControlled("kitchen")
    }

    @Test func waitsUntilTheAppIsOnTheScreen() async throws {
        follower.isOnScreen = false
        kitchen()
        try await staysAt(nil)
        follower.isOnScreen = true
        #expect(remote.device?.deviceId == "kitchen")
    }

    @Test func theSwitchWorksAtOnceButNeverEndsAChoice() async throws {
        settings.followsDevices = false
        kitchen()
        try await staysAt(nil)
        settings.followsDevices = true
        try await isControlled("kitchen")
        settings.followsDevices = false
        try await isControlled(nil)
        remote.control("kitchen")
        settings.followsDevices = true
        try await all.quiet()
        settings.followsDevices = false
        try await staysAt("kitchen")
    }

    /// Also after a break. What the device starts later is new.
    @Test func aDeviceThatWasLeftStaysLeft() async throws {
        kitchen()
        try await isControlled("kitchen")
        remote.stopControlling()
        kitchen()
        try await staysAt(nil)
        all.core.hear([], connected: false)
        try await all.quiet()
        kitchen()
        try await staysAt(nil)
        office(plays: false)
        try await all.quiet()
        kitchen()
        try await isControlled("kitchen")
    }

    @Test func goesWhereTheMusicGoes() async throws {
        kitchen()
        try await isControlled("kitchen")
        // What is shown stays until the next device has answered.
        office(settled: false)
        try await staysAt("kitchen")
        office(settled: true)
        try await isControlled("office")
        office(plays: false)
        try await staysAt("office")
        kitchen(plays: false)
        try await isControlled(nil)
    }

    @Test func pausingFromHereKeepsThePlayButton() async throws {
        kitchen()
        try await isControlled("kitchen")
        remote.togglePlay()
        kitchen(plays: false)
        try await staysAt("kitchen")
    }

    @Test func aChosenDeviceStays() async throws {
        kitchen(plays: false)
        try await all.eventually { all.devices.activeID == "kitchen" }
        remote.control("kitchen")
        office()
        try await staysAt("kitchen")
    }

    /// Another device becomes the active one meanwhile.
    @Test func aDeviceThatIsAwayIsAwaited() async throws {
        kitchen()
        try await isControlled("kitchen")
        all.hear([.fake("office", music: music())], active: "office")
        try await all.eventually { remote.isAway }
        try await staysAt("kitchen")
        office()
        try await staysAt("kitchen")
    }

    @Test func playingHereEndsItUntilThePause() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        player.pause()
        kitchen()
        try await isControlled("kitchen")
        player.resume()
        try await all.eventually { remote.device == nil && player.state == .playing }
        kitchen()
        try await staysAt(nil)
        player.pause()
        kitchen()
        try await isControlled("kitchen")
    }

    /// The listener says first what should play.
    @Test func waitsForAMove() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await all.eventually { player.state == .playing }
        all.mover.move(to: "kitchen")
        try await all.eventually { all.mover.open != nil }
        office()
        try await staysAt(nil)
    }

    // MARK: In the app

    private func app() async throws -> (stage: Stage, plays: () -> Void) {
        let stage = try await Stage()
        stage.services.connection.settings.followsDevices = true
        stage.services.screenChanged(isOnScreen: true)
        try await all.eventually { stage.core.journal.all.contains("link 30") }
        return (stage, {
            stage.core.hear([.fake(CoreStore.deviceID()), .fake("kitchen", music: .fake(["a"], isPlaying: true))], active: "kitchen")
        })
    }

    @Test func theAppFollows() async throws {
        let (stage, plays) = try await app()
        plays()
        try await all.eventually { stage.services.remote.device?.deviceId == "kitchen" }
    }

    /// Control would end the music there.
    @Test func aConnectedSpeakerIsLeftAlone() async throws {
        let (stage, plays) = try await app()
        stage.load(song: 0)
        stage.services.cast.finder.changed(.ready)
        let speaker = CastSpeaker.fake("Kitchen")
        stage.services.cast.finder.show([speaker])
        stage.services.cast.move(to: speaker)
        try await all.eventually { stage.services.cast.state != .none }
        plays()
        try await all.eventually { stage.services.devices.activeID == "kitchen" }
        try await all.quiet()
        #expect(stage.services.remote.device == nil && stage.services.cast.state != .none)
    }
}
