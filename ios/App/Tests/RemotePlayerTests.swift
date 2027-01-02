import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct RemotePlayerTests {
    private let all: DeviceBench
    private var core: FakeCore { all.core }
    private var player: PlayerService { all.player }
    private var remote: RemotePlayer { all.remote }
    private let ids = ["a", "b", "c", "d"]

    init() async throws { all = try await DeviceBench() }

    /// The kitchen plays, and this iPhone controls it.
    private func control(_ music: FfiPlaybackSnapshot? = nil) async throws {
        let music = music ?? .fake(ids, at: 1, seconds: 60, isPlaying: true)
        all.hear([.fake("kitchen", music: music)], active: "kitchen")
        try await all.eventually { all.devices.devices.first?.snapshot != nil }
        remote.control("kitchen")
        try await all.eventually { remote.currentSong.map { remote.isInLibrary($0.id) } ?? true }
    }

    private var commands: [String] { core.answers.commands.map { "\($0)" } }
    private func sent(_ expected: String...) async throws { try await all.eventually { commands == expected } }

    // MARK: What is shown

    @Test func showsTheOtherDevicesSongAndPlace() async throws {
        try await control(.fake(ids, at: 1, seconds: 60, isPlaying: true, heardAt: .now - 4))
        #expect(remote.currentSong?.id == "b" && remote.state == .playing && remote.queue.entries.count == 4)
        #expect(abs(remote.exactPosition - 64) < 1)
        all.clock += 10_000
        #expect(abs(remote.exactPosition - 74) < 1 && remote.duration == 200)
        all.clock += 1_000_000
        #expect(remote.exactPosition == 200)
    }

    @Test(arguments: [-3600.0, 3600]) func aWrongClockThereDoesNotMoveThePlace(off: Double) async throws {
        try await control(.fake(ids, seconds: 60, isPlaying: true, heardAt: .now + off))
        #expect(remote.exactPosition == 60)
        all.clock += 2000
        #expect(remote.exactPosition == 62)
    }

    /// The same report comes again with every change of any device.
    @Test func anOldReportDoesNotTurnBackThePlace() async throws {
        let music = FfiPlaybackSnapshot.fake(ids, seconds: 60, isPlaying: true, heardAt: .now - 3600)
        try await control(music)
        all.clock += 8000
        all.hear([.fake("kitchen", music: music), .fake("office")], active: "kitchen")
        try await all.eventually { all.devices.devices.count == 2 }
        #expect(remote.exactPosition == 68)
    }

    @Test func aNewReportKeepsTheRows() async throws {
        try await control()
        let rows = remote.queue.entries.map(\.id)
        core.hear(.fake(ids, at: 2, isPlaying: true))
        try await all.eventually { remote.currentSong?.id == "c" }
        #expect(remote.queue.entries.map(\.id) == rows)
        core.hear(.fake(["b", "c", "d", "e"], at: 1, isPlaying: true))
        try await all.eventually { remote.queue.entries.last?.songID == "e" }
        #expect(remote.queue.entries.prefix(3).map(\.id) == Array(rows.dropFirst()))
    }

    @Test func showsWhatEndlessAddedThere() async throws {
        var music = FfiPlaybackSnapshot.fake(ids, isPlaying: true)
        music.queueEndless = [false, false, true, true]
        music.endless = true
        try await control(music)
        #expect(remote.hasEndless && remote.queue.entries.map { remote.queue.isEndless($0.id) } == music.queueEndless)
    }

    @Test func theSwitchReachesTheControlledDevice() async throws {
        var music = FfiPlaybackSnapshot.fake(ids, isPlaying: true)
        music.queueEndless = [false, false, true, true]
        music.endless = true
        try await control(music)
        remote.setEndless(false)
        #expect(!remote.hasEndless && remote.queue.entries.map(\.songID) == ["a", "b"])
        try await sent("setEndless(enabled: false)")
        remote.stopControlling()
        #expect(!remote.hasEndless)
    }

    @Test func aSongTheLibraryLacksShowsWhatWasSent() async throws {
        var music = FfiPlaybackSnapshot.fake(["ghost", "a"], isPlaying: true)
        music.queueTracks[0].title = "Far Away"
        music.queueTracks[0].artist = "Somebody"
        all.hear([.fake("kitchen", music: music)], active: "kitchen")
        try await all.eventually { all.devices.activeID == "kitchen" }
        remote.control("kitchen")
        try await all.eventually { remote.isInLibrary("a") }
        #expect(remote.currentSong?.title == "Far Away" && remote.currentSong?.artistName == "Somebody")
        #expect(!remote.isInLibrary("ghost") && remote.isUnknown("ghost") && !remote.isUnknown("a") && !remote.isUnknown("never seen"))
    }

    // MARK: Buttons

    @Test func everyButtonSendsItsCommand() async throws {
        var music = FfiPlaybackSnapshot.fake(ids, at: 1, seconds: 60, isPlaying: true)
        music.queueWindowStart = 900
        try await control(music)
        remote.togglePlay()
        #expect(remote.state == .paused)
        remote.togglePlay()
        #expect(remote.state == .playing)
        remote.next()
        #expect(remote.currentSong?.id == "c" && remote.exactPosition == 0)
        remote.previous()
        #expect(remote.currentSong?.id == "b")
        remote.seek(to: 42)
        #expect(remote.exactPosition == 42)
        remote.jump(to: remote.queue.entries[3].id)
        #expect(remote.currentSong?.id == "d")
        remote.remove(remote.queue.entries[0].id)
        #expect(remote.queue.entries.map(\.songID) == ["b", "c", "d"] && remote.currentSong?.id == "d")
        remote.setShuffled(true)
        remote.setRepeatMode(.all)
        #expect(remote.queue.isShuffled && remote.queue.repeatMode == .all)
        remote.playNext([.fake("e")])
        remote.addToQueue([.fake("a")])
        try await sent(
            "pause", "play", "next", "previous", "seek(positionMs: 42000)", "jumpToQueueIndex(index: 903)",
            "removeFromQueue(index: 900, songId: Optional(\"a\"))", "setShuffle(enabled: true)", "setRepeat(mode: \(String(reflecting: FfiConnectRepeatMode.all)))",
            "enqueueNext(songIds: [\"e\"], takenOut: nil)", "enqueueLast(songIds: [\"a\"])")
        #expect(player.queue.current == nil && all.engine.loaded.isEmpty)
    }

    /// Soulbeet's players start another song by themselves, but not one that only begins again.
    @Test func anotherSongPlaysAfterAPause() async throws {
        try await control()
        remote.togglePlay()
        remote.next()
        #expect(remote.currentSong?.id == "c" && remote.state == .playing)
        remote.togglePlay()
        remote.previous()
        #expect(remote.currentSong?.id == "b" && remote.state == .playing)
        remote.seek(to: 42)
        remote.togglePlay()
        remote.previous()
        #expect(remote.currentSong?.id == "b" && remote.exactPosition == 0 && remote.state == .playing)
        try await sent("pause", "next", "pause", "previous", "seek(positionMs: 42000)", "pause", "previous", "play")
    }

    /// A report that was on its way during the press is older than the press.
    @Test func aPressDoesNotFlickerButTheReportHasTheLastWord() async throws {
        try await control()
        // The second in which old reports wait takes 0.25.
        all.speed = 4
        remote.togglePlay()
        core.hear(.fake(ids, at: 1, seconds: 61, isPlaying: true))
        try await all.quiet()
        #expect(remote.state == .paused)
        try await all.eventually { remote.state == .playing }
    }

    /// Only that device knows its order.
    @Test func shuffledTheNextSongIsNotGuessed() async throws {
        #expect(all.player.isOrderKnown)
        try await control()
        #expect(remote.isOrderKnown && remote.upcoming.map(\.songID) == ["c", "d"])
        try await control(.fake(ids, at: 1, seconds: 2, isPlaying: true, shuffled: true))
        try await all.eventually { remote.queue.isShuffled }
        #expect(!remote.isOrderKnown)
        #expect(remote.upcoming.map(\.songID) == ["a", "c", "d"])
        remote.next()
        #expect(remote.currentSong?.id == "b")
        remote.previous()
        #expect(remote.currentSong?.id == "b")
        try await sent("next", "previous")
        // Nothing holds back what it says.
        all.hear([.fake("kitchen", music: .fake(ids, at: 3, seconds: 0, isPlaying: true, shuffled: true))], active: "kitchen")
        try await all.eventually { remote.currentSong?.id == "d" }
    }

    @Test func aPressThatDoesNotLeaveIsTakenBack() async throws {
        try await control()
        core.answers.cannotSend = true
        remote.togglePlay()
        try await all.eventually { player.notice == "Couldn’t reach Kitchen. Nothing was changed." }
        #expect(remote.state == .playing)
    }

    @Test func anAlbumStartsThere() async throws {
        try await control()
        remote.play(all.bench.songs, at: 2, shuffled: false, from: 12)
        #expect(remote.currentSong?.id == "c" && remote.isActive && remote.exactPosition == 12)
        try await sent(
            "setShuffle(enabled: false)",
            "loadQueue(songIds: [\"a\", \"b\", \"c\", \"d\", \"e\"], startIndex: 2, startPositionMs: 12000, autoplay: true)")
        #expect(player.queue.current == nil)
    }

    @Test func aMixStaysKnownWithAddedSongs() async throws {
        try await control()
        remote.play(Array(all.bench.songs.prefix(2)), at: 0, shuffled: false, source: PlaylistSource(id: "p", songIDs: ["a", "b"]))
        remote.playNext([.fake("c")])
        var music = FfiPlaybackSnapshot.fake(["a", "c", "b", "e"], isPlaying: true)
        music.queueEndless = [false, false, false, true]
        core.hear(music)
        try await all.eventually { remote.state == .playing }
        #expect(remote.source?.id == "p")
        // Somebody started other music there.
        core.hear(.fake(["a", "d"], isPlaying: true))
        try await all.eventually { remote.source == nil }
    }

    @Test func aDroppedSongLeavesThatQueue() async throws {
        try await control(.fake(["a", "b", "a", "c"], at: 1, isPlaying: true))
        remote.forget("a")
        try await sent(
            "removeFromQueue(index: 2, songId: Optional(\"a\"))", "removeFromQueue(index: 0, songId: Optional(\"a\"))")
        #expect(remote.queue.entries.map(\.songID) == ["b", "c"])
    }

    /// Undo is still possible, so the song only stops playing.
    @Test func aSongThatIsAboutToBeDroppedIsSkipped() async throws {
        try await control()
        all.bench.library.hidden.insert("b")
        try await sent("next")
    }

    // MARK: Control

    @Test func controllingPausesTheIPhoneOnly() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await all.eventually { player.state == .playing }
        try await control(.fake(ids, at: 1))
        #expect(player.state == .paused && player.queue.entries.count == 5 && player.currentSong?.id == "a")
        try await all.quiet()
        #expect(commands.isEmpty)
    }

    @Test func stoppingBringsBackTheOwnQueue() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await control()
        remote.stopControlling()
        try await all.quiet()
        #expect(remote.device == nil && player.state == .paused && player.currentSong?.id == "a" && commands.isEmpty)
    }

    @Test func playingHereEndsControl() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await control()
        player.resume()
        try await all.eventually { remote.device == nil && player.state == .playing }
    }

    @Test func movedMusicIsControlledFromHere() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await all.eventually { player.state == .playing }
        all.mover.move(to: "kitchen")
        try await all.eventually { core.answers.moved.count == 1 }
        var music = core.answers.moved[0].music
        music.receipt = FfiMoveReceipt(moveId: core.answers.moved[0].id!, settled: true)
        core.hear(music)
        try await all.eventually { remote.device?.deviceId == "kitchen" }
        #expect(remote.currentSong?.id == "a" && player.state == .paused)
    }

    @Test func musicThatComesBackEndsControl() async throws {
        try await control()
        all.mover.move(to: "me")
        try await all.eventually { all.count("claim") == 1 }
        #expect(remote.device != nil)
        core.hear(.transferPlayback(fromDeviceId: "kitchen", snapshot: .fake(ids, at: 1, isPlaying: true), moveId: nil))
        try await all.eventually { remote.device == nil && player.state == .playing }
    }

    @Test func signingOutEndsControl() async throws {
        try await control()
        remote.close()
        #expect(remote.device == nil && remote.songs.isEmpty && remote.queue.current == nil)
    }

    // MARK: A device that is away

    /// Otherwise no downloaded song could start.
    @Test func offlineOnlyEndsControl() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await control()
        all.bench.connection.settings.isOfflineOnly = true
        try await all.eventually { remote.device == nil }
        #expect(player.state == .paused && player.currentSong?.id == "a")
    }

    @Test func anAwayDeviceKeepsItsSongOnScreen() async throws {
        try await control()
        all.hear([.fake("office")])
        try await all.eventually { remote.isAway }
        remote.next()
        #expect(remote.currentSong?.id == "b" && player.notice == "Couldn’t reach Kitchen. Nothing was changed.")
        try await all.quiet()
        #expect(commands.isEmpty)
        all.hear([.fake("kitchen", music: .fake(ids, at: 3, isPlaying: true))], active: "kitchen")
        try await all.eventually { !remote.isAway && remote.currentSong?.id == "d" }
    }

    /// 60 seconds take 1.2 here.
    @Test func afterAMinuteTheIPhoneIsBack() async throws {
        await player.play(all.bench.songs, at: 0, shuffled: false)
        try await control()
        core.hear([], connected: false)
        try await all.eventually { remote.isAway }
        // Without a connection of its own, the iPhone cannot know.
        try await Task.sleep(for: .milliseconds(1500))
        #expect(remote.device != nil)
        all.hear([.fake("office")])
        try await all.eventually { remote.device == nil }
        #expect(player.notice == "Kitchen disconnected. You’re back on this iPhone." && player.state == .paused)
    }

    /// Two minutes take 2.4 seconds here. Without a connection of its own, the iPhone keeps the device.
    @Test func aLongAbsenceEndsTheSilentTrack() async throws {
        try await control()
        core.hear([], connected: false)
        try await all.eventually { remote.isAway }
        #expect(!remote.isLost)
        for _ in 0..<200 where !remote.isLost { try await Task.sleep(for: .milliseconds(20)) }
        #expect(remote.isLost && remote.device != nil)
        all.hear([.fake("kitchen", music: .fake(ids, at: 1, isPlaying: true))], active: "kitchen")
        try await all.eventually { !remote.isAway }
        #expect(!remote.isLost)
    }

    @Test func aDeviceThatReturnsWithoutMusicIsEmpty() async throws {
        try await control()
        all.hear([.fake("office")])
        try await all.eventually { remote.isAway }
        all.hear([.fake("kitchen")])
        try await all.eventually { !remote.isAway }
        #expect(remote.device != nil && remote.queue.current == nil && remote.state == .stopped)
    }

    @Test func bringsBackMusicOfAnAwayDevice() async throws {
        try await control()
        all.clock += 5000
        all.hear([.fake("office")])
        try await all.eventually { remote.isAway }
        all.clock += 30_000
        all.mover.move(to: "me")
        try await all.eventually { player.state == .playing }
        #expect(remote.device == nil && player.currentSong?.id == "b" && abs((all.engine.starts.last ?? 0) - 65) < 2)
    }
}
