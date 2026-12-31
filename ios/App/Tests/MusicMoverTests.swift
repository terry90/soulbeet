import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct MusicMoverTests {
    private let all: DeviceBench
    private var core: FakeCore { all.core }
    private var player: PlayerService { all.player }
    private var mover: MusicMover { all.mover }
    private let kitchen = FfiMoveEnd(deviceId: "kitchen", name: "Kitchen")
    private final class Seen { var arrived: [FfiMoveEnd] = []; var controlled: [String] = [] }
    private let seen = Seen()

    init() async throws {
        all = try await DeviceBench()
        all.mover.onArrived = { [seen] in seen.arrived.append($0) }
        all.mover.onControl = { [seen] in seen.controlled.append($0) }
    }

    private func play(at index: Int = 0) async throws {
        await player.play(all.bench.songs, at: index, shuffled: false)
        try await all.eventually { player.state == .playing }
    }

    private func answer(settled: Bool = true) {
        var music = core.answers.moved.last!.music
        music.receipt = FfiMoveReceipt(moveId: core.answers.moved.last!.id!, settled: settled)
        core.hear(music)
    }

    private func sent(_ count: Int = 1) async throws { try await all.eventually { core.answers.moved.count == count } }
    private func unanswered() async throws { try await all.eventually { mover.open?.isMoving == false } }

    // MARK: There

    @Test func pausesHereBeforeAnythingIsSent() async throws {
        try await play()
        mover.move(to: "kitchen")
        #expect(player.state == .paused && core.answers.moved.isEmpty && mover.open?.isMoving == true)
        try await sent()
    }

    @Test func sendsQueuePlaceAndWhetherItPlayed() async throws {
        try await play(at: 1)
        player.seek(to: 73)
        mover.move(to: "kitchen")
        try await sent()
        let moved = try #require(core.answers.moved.first)
        #expect(moved.to == "kitchen" && moved.id == mover.open?.id && moved.music.isPlaying)
        #expect(moved.music.songId == "b" && moved.music.queueSongIds == ["a", "b", "c", "d", "e"])
        #expect(moved.music.positionMs == 73_000 && moved.music.receipt == nil)
    }

    @Test func aPausedSongMovesPaused() async throws {
        try await play()
        player.pause()
        mover.move(to: "kitchen")
        try await sent()
        #expect(core.answers.moved.first?.music.isPlaying == false)
    }

    @Test func asksWhenTheOtherHasItsOwnMusic() async throws {
        try await play()
        all.hear([.fake("kitchen", music: .fake(["x", "y"]))])
        try await all.eventually { all.devices.devices.first?.snapshot != nil }
        mover.move(to: "kitchen")
        #expect(mover.question?.device == kitchen && mover.question?.held.songId == "x")
        try await all.quiet()
        #expect(core.answers.moved.isEmpty && player.state == .playing && mover.open == nil)
        mover.closeQuestion()
        #expect(mover.question == nil && player.state == .playing)
    }

    @Test func asksAgainWhenThatMusicHasChanged() async throws {
        try await play()
        all.hear([.fake("kitchen", music: .fake(["y"]))])
        try await all.eventually { all.devices.devices.first?.snapshot != nil }
        mover.move(to: "kitchen", replacing: "x")
        #expect(mover.question?.held.songId == "y" && mover.open == nil)
        mover.move(to: "kitchen", replacing: "y")
        try await sent()
        #expect(mover.question == nil)
    }

    @Test func anAnswerEndsTheMove() async throws {
        try await play()
        mover.move(to: "kitchen")
        try await sent()
        let play = all.bench.reporter.counter.snapshot?.playId
        answer(settled: false)
        try await all.quiet()
        #expect(seen.arrived.isEmpty)
        answer()
        try await all.eventually { seen.arrived == [kitchen] }
        #expect(mover.open == nil && player.state == .paused && player.queue.entries.count == 5)
        #expect(all.bench.reporter.counter.snapshot?.playId != play)
    }

    @Test func withoutAnswerItStaysPausedHere() async throws {
        try await play()
        mover.move(to: "kitchen")
        try await unanswered()
        #expect(player.state == .paused && seen.arrived.isEmpty)
        mover.stay()
        try await all.eventually { player.state == .playing }
        #expect(mover.open == nil && player.currentSong?.id == "a")
    }

    @Test func triesAgain() async throws {
        try await play()
        mover.move(to: "kitchen")
        try await unanswered()
        mover.moveAgain()
        try await sent(2)
        #expect(mover.open?.isMoving == true && core.answers.moved[1].music.isPlaying)
        #expect(core.answers.moved[0].id != core.answers.moved[1].id)
    }

    @Test func aLateAnswerStillCounts() async throws {
        try await play()
        mover.move(to: "kitchen")
        try await unanswered()
        all.clock += 12_000
        answer()
        try await all.eventually { seen.arrived == [kitchen] }
    }

    @Test func afterPlayHereALateAnswerDoesNothing() async throws {
        try await play()
        mover.move(to: "kitchen")
        try await unanswered()
        player.resume()
        try await all.eventually { mover.open == nil }
        answer()
        try await all.quiet()
        #expect(seen.arrived.isEmpty && player.state == .playing)
    }

    @Test func aDeviceThatLeavesEndsTheWait() async throws {
        try await play()
        mover.move(to: "kitchen")
        try await sent()
        all.hear([.fake("office")])
        try await all.eventually(#_sourceLocation) { mover.open?.isMoving == false }
        mover.moveAgain()
        #expect(player.notice == "Couldn’t reach Kitchen. Nothing was changed.")
    }

    @Test func aMessageThatDoesNotLeaveEndsTheWait() async throws {
        try await play()
        core.answers.cannotSend = true
        mover.move(to: "kitchen")
        try await unanswered()
        #expect(player.state == .paused)
    }

    @Test func secondTapWhileMovingDoesNothing() async throws {
        all.hear([.fake("kitchen"), .fake("office")])
        try await play()
        try await all.eventually { all.devices.devices.count == 2 }
        mover.move(to: "kitchen")
        mover.move(to: "office")
        try await all.quiet()
        #expect(core.answers.moved.map(\.to) == ["kitchen"])
    }

    @Test func aDeviceThatIsGoneIsNamed() async throws {
        try await play()
        all.hear([.fake("office")])
        try await all.eventually { all.devices.devices.map(\.deviceId) == ["office"] }
        mover.move(to: "kitchen")
        #expect(player.notice == "Couldn’t reach Kitchen. Nothing was changed." && player.state == .playing)
    }

    @Test func nothingToMoveOnlyControls() async throws {
        all.hear([.fake("kitchen", music: .fake(["x"], isPlaying: true))], active: "kitchen")
        try await all.eventually { all.devices.activeID == "kitchen" }
        mover.move(to: "kitchen")
        #expect(seen.controlled == ["kitchen"] && core.answers.moved.isEmpty)
    }

    // MARK: Here

    @Test func bringsMusicHereFromTheActiveDevice() async throws {
        let music = FfiPlaybackSnapshot.fake(["c", "d"], seconds: 30, isPlaying: true)
        all.hear([.fake("kitchen", music: music)], active: "kitchen")
        try await all.eventually { all.devices.activeID == "kitchen" }
        mover.move(to: "me")
        try await all.eventually { all.count("claim") == 1 }
        #expect(mover.open?.isMoving == true && mover.open?.from == kitchen && player.queue.current == nil)
        core.hear(.transferPlayback(fromDeviceId: "kitchen", snapshot: music, moveId: nil))
        try await all.eventually { player.state == .playing }
        #expect(mover.open == nil && player.currentSong?.id == "c")
    }

    @Test func asksBeforeTheOwnQueueIsLost() async throws {
        try await play()
        player.pause()
        all.hear([.fake("kitchen", music: .fake(["x"], isPlaying: true))], active: "kitchen")
        try await all.eventually { all.devices.activeID == "kitchen" }
        mover.move(to: "me")
        #expect(mover.question?.device.deviceId == "me" && mover.question?.held.songId == "a")
        try await all.quiet()
        #expect(all.count("claim") == 0)
        mover.move(to: "me", replacing: "a")
        try await all.eventually { all.count("claim") == 1 }
    }

    @Test func musicThatDoesNotComeGoesOnWhereItWas() async throws {
        all.hear([.fake("kitchen", music: .fake(["x"], isPlaying: true))], active: "kitchen")
        try await all.eventually { all.devices.activeID == "kitchen" }
        mover.move(to: "me")
        try await unanswered()
        mover.stay()
        try await all.eventually { all.count("to kitchen play") == 1 }
        #expect(mover.open == nil)
    }

    @Test func takesMusicFromADeviceThatIsAway() async throws {
        mover.controlled = { [kitchen] in (kitchen, .fake(["d"], seconds: 20, isPlaying: true)) }
        all.hear([])
        try await all.eventually { all.devices.devices.isEmpty }
        mover.move(to: "me")
        try await all.eventually { player.state == .playing }
        #expect(player.currentSong?.id == "d" && all.count("claim") == 0 && mover.open == nil)
    }

    /// Both would play, or the server would stop the wrong one.
    @Test func aDeviceThatReturnsWithTakenMusicIsPaused() async throws {
        try await takesMusicFromADeviceThatIsAway()
        let there = FfiPlaybackSnapshot.fake(["d"], seconds: 50, isPlaying: true)
        core.hear(.pause)
        try await all.quiet()
        #expect(player.state == .playing)
        all.hear([.fake("kitchen", music: there)], active: "kitchen")
        core.hear(there)
        try await all.eventually { all.count("to kitchen pause") >= 1 }
        #expect(player.state == .playing)
    }

    @Test func aDeviceThatReturnsDuringAPreviewIsPausedToo() async throws {
        try await takesMusicFromADeviceThatIsAway()
        player.hold()
        let there = FfiPlaybackSnapshot.fake(["d"], seconds: 50, isPlaying: true)
        core.hear(.pause)
        all.hear([.fake("kitchen", music: there)], active: "kitchen")
        core.hear(there)
        try await all.eventually { all.count("to kitchen pause") >= 1 }
        #expect(player.isHeld)
        player.letGo()
        #expect(player.state == .playing)
    }

    @Test func musicThatIsPausedDuringAPreviewMayPlayThereAgain() async throws {
        try await takesMusicFromADeviceThatIsAway()
        player.hold()
        player.pause()
        let there = FfiPlaybackSnapshot.fake(["d"], seconds: 50, isPlaying: true)
        all.hear([.fake("kitchen", music: there)], active: "kitchen")
        core.hear(there)
        try await all.quiet()
        #expect(all.count("to kitchen pause") == 0 && player.state == .paused)
    }

    @Test func aDeviceThatReturnsWithOtherMusicWins() async throws {
        try await takesMusicFromADeviceThatIsAway()
        core.hear(.pause)
        let there = FfiPlaybackSnapshot.fake(["x"], isPlaying: true)
        all.hear([.fake("kitchen", music: there)], active: "kitchen")
        core.hear(there)
        try await all.eventually { player.state == .paused }
        #expect(all.count("to kitchen pause") == 0)
    }
}
