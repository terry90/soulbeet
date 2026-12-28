import AVFoundation
import Foundation
import Network
import SoulbeetCore
import Testing

@testable import Soulbeet

extension CastSpeaker {
    static func fake(_ name: String) -> CastSpeaker {
        CastSpeaker(
            record: ["id": name, "fn": name, "md": "Google Nest Mini"],
            endpoint: .service(name: name, type: "_googlecast._tcp", domain: "local.", interface: nil))!
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class CastServiceTests {
    private let bench: PlayerBench
    private let cast: CastService
    private var channels: [FakeCastChannel] = []
    private let kitchen = CastSpeaker.fake("Kitchen")
    private var player: PlayerService { bench.player }
    private var channel: FakeCastChannel { channels[channels.count - 1] }

    init() async throws {
        bench = try await PlayerBench()
        weak var owner: CastServiceTests?
        cast = CastService(
            player: bench.player, connection: bench.connection, memory: CastMemory(defaults: bench.defaults),
            finder: CastFinder(looks: false),
            open: { _ in
                let channel = FakeCastChannel()
                owner?.channels.append(channel)
                return channel
            }, limits: (.milliseconds(300), .milliseconds(400), .milliseconds(20)))
        owner = self
    }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(5)) }
        #expect(condition(), "\(channels.map(\.types)) \(cast.state) \(player.state) \(player.notice ?? "-")", sourceLocation: line)
    }

    /// What was loaded last, as the speaker reports it.
    private func playing(_ state: String = "PLAYING", at seconds: Double) throws -> [String: Any] {
        let item = try #require(channel.last("QUEUE_LOAD")?.items.first)
        return ["playerState": state, "currentTime": seconds, "currentItemId": 1, "media": try #require(item["media"])]
    }

    private func answerLoad(at seconds: Double) async throws {
        try await eventually { channel.last("QUEUE_LOAD") != nil }
        channel.media(channel.last("QUEUE_LOAD")!.request, try playing(at: seconds))
        try await eventually { player.state == .playing }
    }

    private func moveToKitchen() async throws {
        cast.move(to: kitchen)
        try await eventually { !channels.isEmpty && channel.last("LAUNCH") != nil }
        channel.status(channel.last("LAUNCH")!.request)
        try await eventually { cast.state == .on(kitchen) }
    }

    // MARK: The iPhone's volume buttons

    @Test func buttonsAreOursOnlyWithASpeakerAndInFront() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        cast.isInFront = true
        #expect(!cast.takesButtons)
        try await moveToKitchen()
        #expect(cast.takesButtons)
        cast.isInFront = false
        #expect(!cast.takesButtons)
        cast.isInFront = true
        channel.breakDown()
        try await eventually { cast.state == .reconnecting(kitchen) }
        #expect(!cast.takesButtons)
        cast.release()
        #expect(!cast.takesButtons)
    }

    @Test func eachPressIsAStepOfTheSpeaker() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        cast.pressed(1)
        #expect(cast.volume == nil && cast.presses == 0)
        try await moveToKitchen()
        cast.pressed(1)
        #expect(cast.volume == 0.55 && cast.presses == 1)
        cast.pressed(-3)
        #expect(cast.volume == 0.4 && cast.presses == 2)
        try await eventually {
            let sent = (channel.last("SET_VOLUME")?.values["volume"] as? [String: Any])?["level"] as? Double
            return sent == 0.4
        }
        cast.pressed(-20)
        #expect(cast.volume == 0)
        cast.pressed(40)
        #expect(cast.volume == 1)
    }

    // MARK: There and back

    @Test func theMusicGoesOnThereAndComesBack() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        bench.engine.move(to: 42)
        try await moveToKitchen()
        #expect(!bench.engine.isPlaying && bench.engine.currentID == nil && player.isElsewhere && cast.volume == 0.5)
        try await eventually { channel.last("QUEUE_LOAD") != nil }
        let load = channel.last("QUEUE_LOAD")!
        #expect(load.values["currentTime"] as? Double == 42 && load.songs == ["a"] && load.items[0]["autoplay"] as? Bool == true)
        try await answerLoad(at: 42)
        try await eventually { channel.last("QUEUE_INSERT")?.songs == ["b", "c", "d", "e"] }
        channel.media(0, try playing(at: 60))
        try await eventually { player.exactPosition >= 60 }
        cast.moveBack()
        #expect(channel.types.last == "STOP" && channel.isClosed && cast.state == .none && !player.isElsewhere)
        try await eventually { bench.engine.loaded.count == 2 && player.state == .playing }
        #expect(bench.engine.starts.last.map { $0 >= 60 && $0 < 62 } == true)
    }

    @Test func pausedMusicStaysPaused() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        bench.engine.move(to: 42)
        player.pause()
        try await moveToKitchen()
        #expect(player.state == .paused && player.position == 42 && channel.last("QUEUE_LOAD") == nil)
        player.resume()
        try await answerLoad(at: 42)
        #expect(channel.last("QUEUE_LOAD")?.values["currentTime"] as? Double == 42)
        player.pause()
        cast.moveBack()
        #expect(player.state == .paused && bench.engine.loaded.count == 1)
    }

    /// Moving is not a new play.
    @Test func thePlayGoesOn() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        let before = bench.reporter.counter.snapshot?.playId
        try await moveToKitchen()
        try await answerLoad(at: 0)
        #expect(before != nil && bench.reporter.counter.snapshot?.playId == before)
    }

    @Test func aDownloadedSongComesFromTheServer() async throws {
        bench.core.answers.files = ["a", "b"]
        player.isDownloaded = { [core = bench.core] in core.answers.files.contains($0) }
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 0)
        let media = channel.last("QUEUE_LOAD")?.items.first?["media"] as? [String: Any]
        #expect((media?["contentId"] as? String)?.hasPrefix("https://") == true)
    }

    // MARK: What does not touch the speaker

    @Test func theIPhonesConnectionDoesNotMatter() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 0)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        bench.connection.update(isOnline: false, isLimited: false)
        try await Task.sleep(for: .milliseconds(50))
        #expect(player.state == .playing && channel.last("QUEUE_REMOVE") == nil && bench.engine.loaded.count == 1)
        player.next()
        #expect(player.currentSong?.id == "b" && player.notice == nil)
    }

    @Test func aSongItCannotPlayComesAsMP3AndThenIsSkipped() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 0)
        func fail() async throws -> String {
            let count = channel.types.count { $0 == "QUEUE_LOAD" }
            channel.media(channel.last("QUEUE_LOAD")!.request, ["playerState": "IDLE", "idleReason": "ERROR"])
            try await eventually { channel.types.count { $0 == "QUEUE_LOAD" } == count + 1 }
            let media = channel.last("QUEUE_LOAD")!.items[0]["media"] as? [String: Any]
            return URL(string: media?["contentId"] as? String ?? "")?.path ?? ""
        }
        #expect(try await fail() == "/a/mp3320")
        #expect(try await fail() == "/b/original")
        #expect(player.currentSong?.id == "b" && player.notice?.hasPrefix("Skipped") == true)
    }

    // MARK: Going wrong

    @Test func aSpeakerThatDoesNotAnswerChangesNothing() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        cast.move(to: kitchen)
        #expect(cast.state == .connecting(kitchen))
        cast.move(to: .fake("Bath"))
        try await eventually { player.notice == "Couldn’t reach Kitchen. Nothing was changed." }
        #expect(cast.state == .none && player.state == .playing && bench.engine.isPlaying && channels.count == 1 && channel.isClosed)
    }

    @Test func aServerThatNeedsACookieIsToldAtOnce() async throws {
        bench.core.answers.hasNoKey = true
        await player.play(bench.songs, at: 0, shuffled: false)
        cast.move(to: kitchen)
        try await eventually { player.notice == "Your server does not let speakers play its music." }
        #expect(cast.state == .none && channels.isEmpty && player.state == .playing)
    }

    @Test func aLostSpeakerIsLookedForAndThenGivenUp() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        channel.breakDown()
        try await eventually { cast.state == .reconnecting(kitchen) }
        // It never answers. Nothing plays here by itself.
        try await eventually { cast.state == .none }
        #expect(player.notice == "Lost the connection to Kitchen. It may still be playing.")
        #expect(player.state == .paused && player.position >= 30 && !player.isElsewhere && bench.engine.loaded.count == 1)
        #expect(channels.count > 2 && !channels.contains { $0 !== channels[0] && $0.types.contains("LAUNCH") })
    }

    @Test func aLostSpeakerComesBack() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        let load = try playing(at: 35)
        channel.breakDown()
        try await eventually { channels.count == 2 }
        channel.status(channel.last("GET_STATUS")!.request)
        try await eventually { cast.state == .on(kitchen) }
        channel.media(channel.last("GET_STATUS")!.request, load)
        try await eventually { player.position >= 35 }
        #expect(player.state == .playing && player.isElsewhere && channel.last("QUEUE_LOAD") == nil)
    }

    /// The first speaker is lost while the second one is asked, and that one never answers.
    @Test(arguments: [true, false])
    func theFirstSpeakerIsLookedForAgain(isLostBefore: Bool) async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        let first = channel
        if isLostBefore {
            first.breakDown()
            try await eventually { cast.state == .reconnecting(kitchen) }
        }
        let office = CastSpeaker.fake("Office")
        cast.move(to: office)
        try await eventually { channel.last("LAUNCH") != nil }
        if !isLostBefore { first.breakDown() }
        try await Task.sleep(for: .milliseconds(50))
        #expect(cast.state == .connecting(office))
        let count = channels.count
        try await eventually { cast.state == .reconnecting(kitchen) && channels.count > count }
        #expect(player.notice == "Couldn’t reach Office. Nothing was changed.")
        channel.status(channel.last("GET_STATUS")!.request)
        try await eventually { cast.state == .on(kitchen) }
        #expect(player.isElsewhere)
    }

    /// While the iPhone is locked, iOS closes every line.
    @Test func behindTheLockItWaitsWithLooking() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        cast.screenChanged(isOnScreen: false)
        channel.breakDown()
        try await eventually { cast.state == .reconnecting(kitchen) }
        try await Task.sleep(for: .milliseconds(600))
        #expect(cast.state == .reconnecting(kitchen) && channels.count == 1)
        cast.screenChanged(isOnScreen: true)
        try await eventually { channels.count == 2 }
        channel.status(channel.last("GET_STATUS")!.request)
        try await eventually { cast.state == .on(kitchen) }
    }

    /// The silent track keeps the app awake.
    @Test func aLostSpeakerIsLookedForWhileAwake() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        cast.staysAwake = true
        cast.screenChanged(isOnScreen: false)
        channel.breakDown()
        try await eventually { channels.count == 2 }
        channel.status(channel.last("GET_STATUS")!.request)
        try await eventually { cast.state == .on(kitchen) }
        #expect(!cast.isGivenUp)
    }

    /// Outside of the app the speaker stays chosen, and opening the app looks for it again.
    @Test func outsideItGivesUpWithoutLeaving() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        cast.staysAwake = true
        cast.screenChanged(isOnScreen: false)
        channel.breakDown()
        for _ in 0..<500 where !cast.isGivenUp { try await Task.sleep(for: .milliseconds(20)) }
        #expect(cast.isGivenUp && cast.state == .reconnecting(kitchen) && player.isElsewhere)
        cast.screenChanged(isOnScreen: true)
        #expect(!cast.isGivenUp)
    }

    // MARK: Pressed outside of the app

    private func outside() async throws -> (press: OutsidePress, all: DeviceBench) {
        let all = try await DeviceBench()
        let press = OutsidePress(
            player: player, cast: cast, devices: all.devices, remote: all.remote, silent: SilentTrack(silence: FakeSilence()),
            limits: (.milliseconds(20), .milliseconds(1500), .milliseconds(10)))
        press.isOnScreen = false
        return (press, all)
    }

    @Test func aPressLooksForTheLostSpeaker() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        player.pause()
        let (press, _) = try await outside()
        cast.screenChanged(isOnScreen: false)
        channel.breakDown()
        try await eventually { cast.state == .reconnecting(kitchen) }
        #expect(channels.count == 1)
        press.run { [player] in player.setPlaying(true) }
        try await eventually { channels.count == 2 }
        #expect(player.state == .paused)
        channel.status(channel.last("GET_STATUS")!.request)
        try await eventually { player.isActive }
    }

    @Test func aPressForASpeakerThatIsGoneChangesNothing() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        player.pause()
        let (press, _) = try await outside()
        cast.screenChanged(isOnScreen: false)
        channel.breakDown()
        try await eventually { cast.state == .reconnecting(kitchen) }
        press.run { [player] in player.setPlaying(true) }
        for _ in 0..<150 where player.notice == nil { try await Task.sleep(for: .milliseconds(20)) }
        #expect(player.notice == "Couldn’t reach Kitchen. Nothing was changed." && player.state == .paused)
    }

    @Test func pressesOnScreenAndForTheIPhoneActAtOnce() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        let (press, _) = try await outside()
        press.run { [player] in player.setPlaying(false) }
        #expect(player.state == .paused)
    }

    @Test func itNeverTakesTheSpeakerFromOthers() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        channel.status(app: "SPOTIFY", session: "s2")
        try await eventually { player.notice == "Kitchen is playing something else." }
        #expect(player.state == .paused && !player.isElsewhere && cast.state == .none && channel.last("STOP") == nil)
    }

    @Test func offlineOnlyBringsTheMusicBackPaused() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        bench.connection.settings.isOfflineOnly = true
        try await eventually { cast.state == .none }
        #expect(player.state == .paused && channel.types.last == "STOP")
        cast.move(to: kitchen)
        #expect(cast.state == .none)
    }

    @Test func closingTheAccountStopsTheSpeaker() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 30)
        cast.close()
        #expect(channel.types.last == "STOP" && channel.isClosed && cast.state == .none && cast.volume == nil)
    }

    @Test func aCallDoesNotPauseTheSpeaker() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        try await answerLoad(at: 0)
        let artwork = ArtworkStore { nil }
        let controls = SystemControls(player: player, artwork: artwork)
        controls.interrupted([AVAudioSessionInterruptionTypeKey: AVAudioSession.InterruptionType.began.rawValue])
        #expect(player.state == .playing)
    }

    // MARK: Asleep and closed

    @Test func songsThatPassedCountOnceEach() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(50))
        let engine = FakeEngine()
        engine.ahead = 3
        player.setEngine(engine, isElsewhere: true)
        try await eventually { engine.upcoming.count == 3 }
        engine.onEvent?(.passed([.init(id: "a", ago: 430), .init(id: "b", ago: 230)], heard: 30))
        engine.pass(2)
        engine.move(to: 31)
        #expect(player.currentSong?.id == "c")
        var plays: [String] { bench.core.journal.all.filter { $0.hasPrefix("play ") } }
        try await eventually { plays.count == 2 }
        #expect(plays == ["play a true", "play b true"] && bench.reporter.counter.snapshot?.listenedMs ?? 0 >= 30_000)
        // Nobody can tell whether a Discovery song was heard or skipped.
        bench.core.answers.isDiscovery = true
        engine.onEvent?(.passed([.init(id: "c", ago: 230)], heard: 30))
        engine.pass(1)
        try await Task.sleep(for: .milliseconds(100))
        #expect(plays.count == 2)
    }

    /// Mostly skipped, then the iPhone was locked.
    @Test func aSongThatWasSkippedToItsEndDoesNotCount() async throws {
        await player.play(bench.songs, at: 0, shuffled: false)
        try await Task.sleep(for: .milliseconds(50))
        let engine = FakeEngine()
        engine.ahead = 3
        player.setEngine(engine, isElsewhere: true)
        try await eventually { engine.upcoming.count == 3 }
        player.seek(to: 180)
        engine.move(to: 180)
        engine.onEvent?(.passed([.init(id: "a", ago: 430), .init(id: "b", ago: 230)], heard: 30))
        engine.pass(2)
        try await eventually { bench.core.journal.all.contains { $0.hasPrefix("play ") } }
        try await Task.sleep(for: .milliseconds(50))
        #expect(bench.core.journal.all.filter { $0.hasPrefix("play ") } == ["play b true"])
    }

    private func restart(_ defaultsDate: Date = .now, speaker: String = "Kitchen") async throws -> CastMemory {
        let memory = CastMemory(defaults: bench.defaults)
        memory.save(.init(speaker: speaker, session: "s1", date: defaultsDate))
        var queue = PlayQueue()
        queue.start(bench.songs.map(\.id), at: 1, shuffled: false)
        player.restore(queue, songs: bench.songs, position: 20)
        cast.finder.show([kitchen])
        cast.resume()
        return memory
    }

    private func found(_ song: String, place: Int, _ state: String = "PLAYING") -> [String: Any] {
        let own: [String: Any] = ["id": UUID().uuidString, "song": song, "place": place]
        return ["playerState": state, "currentTime": 33, "currentItemId": 5, "media": ["customData": own]]
    }

    private func answerJoining(_ values: [String: Any]) async throws {
        try await eventually { channels.last?.last("GET_STATUS") != nil }
        channel.status(channel.last("GET_STATUS")!.request)
        try await eventually { channel.types.suffix(2) == ["CONNECT", "GET_STATUS"] }
        channel.media(channel.last("GET_STATUS")!.request, values)
    }

    @Test func afterANewStartItGoesOnWithTheSpeaker() async throws {
        let memory = try await restart()
        try await answerJoining(found("d", place: 3))
        try await eventually { cast.state == .on(kitchen) && player.state == .playing }
        #expect(player.currentSong?.id == "d" && player.position == 33 && player.isElsewhere && bench.engine.loaded.isEmpty)
        #expect(channel.last("LAUNCH") == nil && channel.last("QUEUE_LOAD") == nil && memory.load() != nil)
        // The list from before makes room for the one from now.
        try await eventually { channel.last("QUEUE_GET_ITEM_IDS") != nil }
        channel.say(["type": "QUEUE_ITEM_IDS", "requestId": channel.last("QUEUE_GET_ITEM_IDS")!.request, "itemIds": [4, 5, 6, 7]], from: "t-s1", .media)
        try await eventually { channel.last("QUEUE_REMOVE")?.values["itemIds"] as? [Int] == [6, 7] }
        channel.media(channel.last("QUEUE_REMOVE")!.request, found("d", place: 3).merging(["currentTime": 34]) { $1 })
        try await eventually { channel.last("QUEUE_INSERT")?.songs == ["e"] }
    }

    /// The app does not know the address of a song that it did not load itself.
    @Test func aFoundSongPlaysAgainAfterItWasStoppedByVoice() async throws {
        _ = try await restart()
        var stopped = found("d", place: 3)
        try await answerJoining(stopped)
        try await eventually { player.state == .playing }
        stopped.merge(["playerState": "IDLE", "idleReason": "CANCELLED"]) { $1 }
        channel.media(0, stopped)
        try await eventually { player.state == .paused }
        player.resume()
        try await eventually { channel.last("QUEUE_LOAD")?.songs == ["d"] }
        #expect(channel.last("QUEUE_LOAD")?.values["currentTime"] as? Double ?? 0 >= 33)
    }

    @Test func aSongAtAnotherPlaceIsFoundByItself() async throws {
        _ = try await restart()
        try await answerJoining(found("e", place: 0, "PAUSED"))
        try await eventually { cast.state == .on(kitchen) }
        #expect(player.currentSong?.id == "e" && player.state == .paused && player.queue.currentIndex == 4)
    }

    @Test func whatIsNotOursIsLeftAlone() async throws {
        let memory = try await restart()
        try await answerJoining(found("unknown", place: 0))
        try await eventually { memory.load() == nil }
        #expect(cast.state == .none && !player.isElsewhere && player.currentSong?.id == "b" && channel.last("STOP") == nil)
        #expect(player.notice == nil)
    }

    @Test func anOldMemoryIsForgotten() async throws {
        let memory = try await restart(.now - 13 * 3600)
        try await Task.sleep(for: .milliseconds(100))
        #expect(channels.isEmpty && memory.load() == nil)
    }

    @Test func musicThatWasStartedMeanwhileWins() async throws {
        let memory = try await restart()
        try await eventually { channels.last?.last("GET_STATUS") != nil }
        await player.play(bench.songs, at: 0, shuffled: false)
        try await answerJoining(found("d", place: 3))
        try await eventually { memory.load() == nil }
        #expect(cast.state == .none && player.currentSong?.id == "a" && player.state == .playing)
    }

    @Test func leavingForgetsTheSpeaker() async throws {
        let memory = CastMemory(defaults: bench.defaults)
        await player.play(bench.songs, at: 0, shuffled: false)
        try await moveToKitchen()
        #expect(memory.load()?.speaker == "Kitchen" && memory.load()?.session == "s1")
        cast.moveBack()
        #expect(memory.load() == nil)
    }
}
