import Foundation
import Observation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class ClipsTests {
    private let bench: PlayerBench
    private let output = FakeClipOutput()
    private let time = FakeTime()
    private let clips: Clips
    private var player: PlayerService { bench.player }

    init() async throws {
        bench = try await PlayerBench()
        let session = bench.session
        clips = Clips(
            player: bench.player, connection: bench.connection, output: output, offers: { true }, clock: { [time] in time.now },
            wait: { [time] in try await time.wait($0) }
        ) { session.core }
    }

    private func quiet() async throws { try await Task.sleep(for: .milliseconds(30)) }
    private func startMusic() async throws {
        await player.play(bench.songs, at: 1, shuffled: false)
        try await bench.eventually { player.state == .playing }
        bench.engine.move(to: 42)
    }
    /// Until it can be heard.
    private func hear(_ key: String = "a", attempt: UInt64 = 1) {
        clips.press(key, FakeClip())
        output.onReport(attempt, .ready)
        output.onReport(attempt, .sounding)
    }

    // MARK: One attempt

    @Test func loadsInSilenceAndSoundsWhenItCan() {
        clips.press("a", FakeClip("https://clips.invalid/a"))
        #expect(output.told == ["load 1"] && output.addresses.map(\.absoluteString) == ["https://clips.invalid/a"])
        #expect(clips.phase(of: "a") == .starting && clips.phase(of: "b") == .idle && clips.phase(of: nil) == .idle)
        output.onReport(1, .ready)
        #expect(output.told == ["load 1", "open", "play 1"] && clips.phase(of: "a") == .starting)
        output.onReport(1, .sounding)
        #expect(clips.phase(of: "a") == .playing)
    }

    @Test func showsThatItIsBusyOnlyAfterAWhile() async throws {
        clips.press("a", FakeClip())
        try await time.pass(179)
        #expect(clips.phase(of: "a") == .starting)
        try await time.pass(1)
        #expect(clips.phase(of: "a") == .busy)
    }

    @Test func aSecondTapStopsItAtAnyTime() async throws {
        clips.press("a", FakeClip())
        clips.press("a", FakeClip())
        #expect(output.told == ["load 1", "stop 1"] && clips.live == nil)
        hear("a", attempt: 2)
        clips.press("a", FakeClip())
        #expect(output.told.last == "stop 2" && clips.live == nil)
        try await quiet()
        #expect(output.told.last == "close")
    }

    @Test func anotherRowTakesItsPlace() async throws {
        hear("a")
        output.forget()
        clips.press("b", FakeClip("https://clips.invalid/b"))
        #expect(output.told == ["stop 1", "load 2"] && clips.live?.key == "b" && output.addresses.last?.path() == "/b")
        // The one before can still say something.
        output.onReport(1, .sounding)
        output.onReport(1, .ended)
        #expect(clips.phase(of: "b") == .starting && !output.told.contains("play 1"))
        output.onReport(2, .ready)
        #expect(output.told.suffix(2) == ["open", "play 2"])
        try await quiet()
        #expect(!output.told.contains("close"))
    }

    @Test func givesUpInSilenceWhenItTakesTooLong() async throws {
        clips.press("a", FakeClip())
        try await time.pass(1500)
        #expect(clips.phase(of: "a") == .busy)
        try await time.pass(1)
        #expect(clips.live == nil && output.told.prefix(2) == ["load 1", "stop 1"] && player.notice == nil)
        output.onReport(1, .ready)
        #expect(!output.told.contains("play 1") && clips.live == nil)
    }

    @Test func nothingIsHeardAfterTheDeadline() async throws {
        // Ready in time, but the speaker is slow.
        output.delay = 300
        clips.press("a", FakeClip())
        time.jump(1300)
        output.onReport(1, .ready)
        #expect(output.told == ["load 1", "stop 1"] && clips.live == nil)
        // Opening takes too long.
        output.delay = 0
        output.onOpen = { [time] in time.jump(600) }
        clips.press("a", FakeClip())
        time.jump(1000)
        output.onReport(2, .ready)
        #expect(!output.told.contains("play 2") && clips.live == nil)
        // It was told to sound in time and did not.
        output.onOpen = {}
        clips.press("a", FakeClip())
        output.onReport(3, .ready)
        time.jump(1501)
        output.onReport(3, .sounding)
        #expect(output.told.contains("stop 3") && clips.live == nil)
    }

    @Test func endsByItselfOrAfterItsLength() async throws {
        hear("a")
        output.onReport(1, .ended)
        #expect(clips.live == nil)
        hear("b", attempt: 2)
        try await time.pass(29_999)
        #expect(clips.phase(of: "b") == .playing)
        try await time.pass(1)
        #expect(clips.live == nil && output.told.contains("stop 2"))
    }

    @Test func tellsHowMuchWasHeard() async throws {
        #expect(clips.part == 0)
        clips.press("a", FakeClip(seconds: 20))
        time.jump(500)
        #expect(clips.part == 0)
        output.onReport(1, .ready)
        output.onReport(1, .sounding)
        time.jump(5000)
        #expect(clips.part == 0.25)
        clips.leave()
        #expect(clips.part == 0)
    }

    /// The page can forget it meanwhile.
    @Test func namesTheOtherEditionFromTheTapToTheEnd() {
        clips.press("a", FakeClip(from: "Tide (Deluxe)"))
        #expect(clips.edition(of: "a") == "Tide (Deluxe)" && clips.edition(of: "b") == nil && clips.edition(of: nil) == nil)
        output.onReport(1, .ready)
        output.onReport(1, .sounding)
        #expect(clips.edition(of: "a") == "Tide (Deluxe)")
        output.onReport(1, .ended)
        #expect(clips.edition(of: "a") == nil)
        hear("a", attempt: 2)
        #expect(clips.edition(of: "a") == nil)
        clips.press("b", FakeClip(from: "Tide (Live)"))
        #expect(clips.edition(of: "a") == nil && clips.edition(of: "b") == "Tide (Live)")
        clips.press("b", FakeClip(from: "Tide (Live)"))
        #expect(clips.edition(of: "b") == nil)
    }

    @Test func onlySafeAddressesAreOpened() {
        for address in ["http://clips.invalid/a", "file:///a", "", "nonsense"] { clips.press("a", FakeClip(address)) }
        clips.press("a", nil)
        #expect(output.told.isEmpty && clips.live == nil)
    }

    // MARK: The music

    @Test func musicPausesOnlyOnceTheClipCanSoundAndGoesOnAfterwards() async throws {
        try await startMusic()
        let (queue, loaded) = (player.queue.entries, bench.engine.loaded)
        clips.press("x", FakeClip())
        #expect(player.state == .playing)
        output.onReport(1, .ready)
        #expect(player.state == .paused && !bench.engine.isPlaying && player.isHeld)
        output.onReport(1, .sounding)
        output.onReport(1, .ended)
        #expect(player.state == .playing && bench.engine.isPlaying && !player.isHeld)
        // Nothing else of it has changed.
        #expect(player.queue.entries == queue && player.position == 42 && bench.engine.seeks.isEmpty && bench.engine.loaded == loaded)
        try await quiet()
        #expect(!output.told.contains("close"))
    }

    @Test func musicThatDoesNotPlayStaysAsItIs() async throws {
        try await startMusic()
        player.pause()
        hear("a")
        output.onReport(1, .ended)
        #expect(player.state == .paused)
        try await quiet()
        #expect(output.told.last == "close")
    }

    @Test func musicGoesOnWhenNothingCouldBeHeard() async throws {
        try await startMusic()
        output.canOpen = false
        clips.press("a", FakeClip())
        output.onReport(1, .ready)
        #expect(player.state == .playing && clips.live == nil && !output.told.contains("play 1"))
        output.canOpen = true
        clips.press("a", FakeClip())
        output.onReport(2, .ready)
        output.onReport(2, .failed)
        #expect(player.state == .playing && clips.live == nil)
    }

    @Test func musicWaitsForTheLastOfSeveralClips() async throws {
        try await startMusic()
        hear("a")
        hear("b", attempt: 2)
        #expect(player.state == .paused && player.isHeld)
        clips.leave()
        #expect(player.state == .playing)
    }

    @Test func whatTheListenerDoesWithTheMusicWins() async throws {
        let actions: [(name: String, act: (PlayerService) -> Void, then: PlayerService.State)] = [
            ("pause", { $0.pause() }, .paused), ("resume", { $0.resume() }, .playing), ("toggle", { $0.togglePlay() }, .playing),
            ("seek", { $0.seek(to: 5) }, .paused), ("next", { $0.next() }, .playing), ("previous", { $0.previous() }, .playing),
        ]
        for (index, action) in actions.enumerated() {
            try await startMusic()
            hear("a", attempt: UInt64(index + 1))
            #expect(player.isHeld && player.state == .paused, "\(action.name)")
            action.act(player)
            #expect(clips.live == nil && !player.isHeld && output.told.contains("stop \(index + 1)"), "\(action.name)")
            try await quiet()
            #expect(player.state == action.then, "\(action.name)")
        }
    }

    @Test func otherMusicStopsAClipThatStillLoads() async throws {
        clips.press("a", FakeClip())
        try await startMusic()
        #expect(clips.live == nil && player.state == .playing && output.told.contains("stop 1"))
    }

    @Test func anInterruptionDoesNotBringTheMusicBack() async throws {
        try await startMusic()
        hear("a")
        output.onReport(1, .interrupted)
        #expect(clips.live == nil && player.state == .paused)
        player.resume()
        #expect(player.state == .playing)
    }

    @Test func nothingHoldsTheMusicOnceTheClipWasInterrupted() async throws {
        try await startMusic()
        hear("a")
        output.onReport(1, .interrupted)
        #expect(!player.isHeld && !player.canShareSong)
        // Another device wants silence, and it is silent already.
        player.pause()
        #expect(!player.canShareSong)
    }

    @Test func aSongThatCannotPlayMeanwhileDoesNotKeepTheMusicPaused() async throws {
        try await startMusic()
        hear("a")
        bench.engine.fail()
        try await bench.eventually { bench.engine.loaded.count == 2 }
        bench.engine.fail()
        try await bench.eventually { bench.engine.loaded.last == "c/original" }
        #expect(clips.phase(of: "a") == .playing && player.state == .paused && !bench.engine.isPlaying)
        output.onReport(1, .ended)
        #expect(player.state == .playing && player.currentSong?.id == "c")
    }

    @Test func aSongThatEndsAsTheClipStartsLetsTheNextOneWait() async throws {
        try await startMusic()
        try await bench.eventually { bench.engine.next != nil }
        hear("a")
        bench.engine.pass(1)
        #expect(player.state == .paused && player.currentSong?.id == "c" && clips.live != nil)
        clips.leave()
        #expect(player.state == .playing)
    }

    @Test func musicThatIsFoundMeanwhileIsNotHeardOverTheClip() async throws {
        let (songs, player) = (bench.songs, player)
        await player.play([songs[0]], at: 0, shuffled: false)
        player.askForMore = {
            Task {
                player.addEndless([(songs[1], "")])
                return true
            }
        }
        hear("a")
        bench.engine.finish()
        #expect(clips.live == nil && output.told.contains("stop 1"))
        try await bench.eventually { player.state == .playing && player.currentSong?.id == "b" }
    }

    @Test func leavesHistoryScrobblesAndSavedPlacesAlone() async throws {
        try await startMusic()
        bench.time += 5
        try await quiet()
        let song = player.queue.current?.id
        var songs = 0
        player.observe { if case .song = $0 { songs += 1 } }
        hear("a")
        try await time.pass(20_000)
        clips.leave()
        #expect(songs == 0 && player.queue.current?.id == song && player.position == 42)
        #expect(!bench.core.journal.all.contains { $0.contains("scrobble") || $0.hasPrefix("play") })
    }

    // MARK: What ends it

    @Test func leavingEndsItAndTheMusicGoesOn() async throws {
        try await startMusic()
        hear("a")
        clips.keep(["b", "a"])
        #expect(clips.live != nil)
        clips.keep(["b"])
        #expect(clips.live == nil && player.state == .playing)
    }

    @Test func aChangeOfAccountEndsItAndTheMusicStaysPaused() async throws {
        try await startMusic()
        hear("a")
        clips.close()
        #expect(clips.live == nil && player.state == .paused)
        player.close()
        #expect(!player.isHeld)
    }

    @Test func goingOfflineEndsItAndNothingStarts() async throws {
        hear("a")
        bench.connection.update(isOnline: false, isLimited: false)
        try await bench.eventually { clips.live == nil }
        output.forget()
        clips.press("a", FakeClip())
        #expect(output.told.isEmpty)
        #expect(await clips.find(FfiClipAsk(keys: ["a"], region: nil, words: nil)) == nil)
        #expect(!bench.core.journal.all.contains { $0.hasPrefix("clips") })
    }

    @Test func theMusicGoesOnWhenTheServerStopsOfferingPreviewsAndWaitsForAnotherDevice() async throws {
        let (session, world) = (bench.session, ClipWorld())
        let clips = Clips(
            player: player, connection: bench.connection, output: output, offers: { world.offers }, isElsewhere: { world.isElsewhere },
            clock: { [time] in time.now }, wait: { [time] in try await time.wait($0) }
        ) { session.core }
        try await startMusic()
        clips.press("a", FakeClip())
        output.onReport(1, .ready)
        #expect(player.state == .paused)
        world.offers = false
        try await bench.eventually { clips.live == nil && player.state == .playing }
        world.offers = true
        try await quiet()
        clips.press("a", FakeClip())
        output.onReport(2, .ready)
        world.isElsewhere = true
        try await bench.eventually { clips.live == nil }
        #expect(player.state == .paused)
    }

    @Test func theOutputIsLeftToWhoeverNeedsIt() async throws {
        let session = bench.session
        let clips = Clips(
            player: player, connection: bench.connection, output: output, offers: { true }, isOutputTaken: { true },
            clock: { [time] in time.now }, wait: { [time] in try await time.wait($0) }
        ) { session.core }
        clips.press("a", FakeClip())
        output.onReport(1, .ready)
        clips.leave()
        try await quiet()
        #expect(!output.told.contains("close"))
    }
}

@MainActor
@Observable
private final class ClipWorld {
    var offers = true
    var isElsewhere = false
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ClipOfferTests {
    @Test func musicOnAnotherDeviceTakesTheButtonsAway() async throws {
        let all = try await DeviceBench()
        let (output, remote, player) = (FakeClipOutput(), all.remote, all.player)
        let session = all.bench.session
        let clips = Clips(
            player: player, connection: all.bench.connection, output: output,
            offers: { true }, isElsewhere: { remote.device != nil || player.isElsewhere }
        ) { session.core }
        #expect(clips.isOffered)
        clips.press("a", FakeClip())
        output.onReport(1, .ready)
        output.onReport(1, .sounding)
        player.setEngine(FakeEngine(), isElsewhere: true)
        #expect(!clips.isOffered && clips.live == nil)
        clips.press("a", FakeClip())
        #expect(clips.live == nil)
    }

    /// Songs that are looked up for Play on another device or for a download still start afterwards.
    @Test func theEndOfAClipIsNoChoiceOfMusic() async throws {
        let all = try await DeviceBench()
        await all.player.play(all.bench.songs, at: 0, shuffled: false)
        try await all.eventually { all.player.state == .playing }
        let turn = all.arriving.turn
        all.player.hold()
        all.player.letGo()
        #expect(all.arriving.turn == turn && all.player.state == .playing)
        all.player.pause()
        all.player.resume()
        #expect(all.arriving.turn == turn + 1)
    }
}
