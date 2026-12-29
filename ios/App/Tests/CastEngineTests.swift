import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class CastEngineTests {
    private let channel = FakeCastChannel()
    private var time = 1000.0
    private var engine: CastEngine!
    private var events: [EngineEvent] = []
    private var losses: [CastEngine.Loss] = []

    init() {
        engine = CastEngine { [unowned self] in time }
        engine.onEvent = { [unowned self] in if $0 != .moved { events.append($0) } }
        engine.onLost = { [unowned self] in losses.append($0) }
    }

    isolated deinit { engine.disconnect() }

    private func song(_ id: String, at place: Int = 0, seconds: Int64 = 200) -> EngineSong {
        var track = FfiTrack.fake(id).on("flac")
        track.durationSecs = seconds
        let address = "https://example.com/rest/stream?u=a&t=b&s=c&id=\(id)&format=raw"
        return EngineSong(id: UUID(), source: .streamUrl(url: address, format: "flac", bitRate: nil, headers: []), song: track, place: place)
    }

    private func songs(_ count: Int) -> [EngineSong] { (1...count).map { song("n\($0)", at: $0) } }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(5)) }
        #expect(condition(), "\(channel.types) \(events)", sourceLocation: line)
    }

    /// Everything that was said before is heard.
    private func settle() async throws { try await Task.sleep(for: .milliseconds(30)) }

    private func about(_ song: EngineSong) -> [String: Any] { ["customData": ["id": song.id.uuidString]] }

    private func playing(_ song: EngineSong, _ number: Int = 1, at seconds: Double = 0, _ state: String = "PLAYING") -> [String: Any] {
        ["playerState": state, "currentTime": seconds, "currentItemId": number, "media": about(song)]
    }

    /// Opens the player and starts a song.
    private func start(_ song: EngineSong, at seconds: Double = 0, next: [EngineSong] = []) async throws {
        engine.connect(channel)
        channel.status(try #require(channel.last("LAUNCH")).request)
        try engine.load(song, at: seconds)
        engine.play()
        try engine.setUpcoming(next)
        try await eventually { channel.last("QUEUE_LOAD") != nil }
        channel.media(try #require(channel.last("QUEUE_LOAD")).request, playing(song, at: seconds))
        try await eventually { events.contains(.playing) }
    }

    /// Accepts what was added to the list, and gives the songs numbers from 2 on.
    private func acceptList(_ current: EngineSong, _ next: [EngineSong]) async throws {
        var answered = 0
        while answered < next.count {
            let done = channel.sent.filter { $0.type == "QUEUE_INSERT" }.count
            let insert = try #require(channel.last("QUEUE_INSERT"))
            answered += insert.items.count
            var status = playing(current)
            status["items"] = next.prefix(answered).enumerated().map { ["itemId": $0 + 2, "customData": ["id": $1.id.uuidString]] as [String: Any] }
            channel.media(insert.request, status)
            if answered < next.count { try await eventually { channel.sent.filter { $0.type == "QUEUE_INSERT" }.count > done } }
        }
        try await settle()
    }

    // MARK: Starting

    @Test func opensThePlayerAndLoadsTheSong() async throws {
        let one = song("a", at: 4)
        try await start(one, at: 42)
        #expect(channel.types == ["CONNECT", "LAUNCH", "CONNECT", "QUEUE_LOAD"])
        #expect(channel.sent[1].values["appId"] as? String == "CC1AD845" && channel.sent[2].destination == "t-s1")
        let load = channel.sent[3]
        #expect(load.values["currentTime"] as? Double == 42 && load.songs == ["a"] && load.items[0]["autoplay"] as? Bool == true)
        let media = try #require(load.items[0]["media"] as? [String: Any])
        #expect(media["contentType"] as? String == "audio/flac" && (media["contentId"] as? String)?.contains("id=a") == true)
        #expect((media["customData"] as? [String: Any])?["place"] as? Int == 4)
        #expect(events == [.playing] && engine.position == 42 && engine.volume == 0.5 && engine.session == "s1")
    }

    @Test func aPausedSongIsLoadedPaused() async throws {
        engine.connect(channel)
        channel.status(2)
        try engine.load(song("a"), at: 42)
        try await eventually { channel.last("QUEUE_LOAD") != nil }
        #expect(channel.last("QUEUE_LOAD")?.items[0]["autoplay"] as? Bool == false)
    }

    @Test func whatIsPressedWhileItLoadsFollows() async throws {
        let one = song("a")
        engine.connect(channel)
        channel.status(2)
        try engine.load(one, at: 10)
        engine.play()
        try await eventually { channel.last("QUEUE_LOAD") != nil }
        engine.pause()
        engine.seek(to: 90)
        channel.media(channel.last("QUEUE_LOAD")!.request, playing(one, at: 10))
        try await eventually { channel.types.suffix(2) == ["SEEK", "PAUSE"] }
        #expect(channel.last("SEEK")?.values["currentTime"] as? Double == 90 && events.isEmpty && engine.position == 90)
        channel.media(channel.last("PAUSE")!.request, playing(one, at: 90, "PAUSED"))
        engine.play()
        try await eventually { channel.types.last == "PLAY" }
        #expect(channel.sent.filter { $0.type == "QUEUE_LOAD" }.count == 1)
    }

    @Test func aDownloadedFileCannotBeSent() {
        let file = EngineSong(id: UUID(), source: .localFile(path: "x", format: "mp3", bitRate: nil), song: .fake("a"), place: 0)
        #expect(throws: PlaybackError.self) { try engine.load(file, at: 0) }
    }

    // MARK: The list

    @Test func theSongsAheadFollowInSmallParts() async throws {
        let one = song("a"), next = songs(50)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        let parts = channel.sent.filter { $0.type == "QUEUE_INSERT" }
        #expect(parts.map(\.items.count) == [20, 20, 10] && parts.flatMap(\.songs) == next.map(\.song.id))
        #expect(parts.allSatisfy { $0.values["mediaSessionId"] as? Int == 7 && $0.destination == "t-s1" })
    }

    @Test func aChangedListTakesOnlyTheRestAway() async throws {
        let one = song("a"), next = songs(4), new = song("new")
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        try engine.setUpcoming([next[0], new, next[1]])
        let remove = try #require(channel.last("QUEUE_REMOVE"))
        #expect(remove.values["itemIds"] as? [Int] == [3, 4, 5])
        channel.media(remove.request, playing(one, at: 30))
        try await eventually { channel.last("QUEUE_INSERT")?.songs == ["new", "n2"] }
        #expect(channel.sent.filter { $0.type == "QUEUE_LOAD" }.count == 1 && events.allSatisfy { $0 == .playing })
    }

    @Test func asksForTheNumbersWhenTheyWereNotTold() async throws {
        let one = song("a"), next = songs(3)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        channel.media(channel.last("QUEUE_INSERT")!.request, playing(one))
        try await settle()
        try engine.setUpcoming([next[0]])
        let question = try #require(channel.last("QUEUE_GET_ITEM_IDS"))
        // Songs that were played are listed, too.
        channel.say(["type": "QUEUE_ITEM_IDS", "requestId": question.request, "itemIds": [9, 1, 12, 13, 14]], from: "t-s1", .media)
        try await eventually { channel.last("QUEUE_REMOVE")?.values["itemIds"] as? [Int] == [13, 14] }
    }

    @Test func aRefusedListStillPlaysOn() async throws {
        let one = song("a"), next = songs(2)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        channel.say(["type": "INVALID_REQUEST", "requestId": channel.last("QUEUE_INSERT")!.request], from: "t-s1", .media)
        try await settle()
        channel.media(0, ["playerState": "IDLE", "idleReason": "FINISHED"])
        try await eventually { channel.last("QUEUE_LOAD")?.songs == ["n1"] }
        #expect(events.last == .started(next[0].id))
    }

    // MARK: Buttons

    @Test func pressesNameTheMusic() async throws {
        let one = song("a")
        try await start(one)
        engine.pause()
        #expect(channel.types.last == "PAUSE" && channel.sent.last?.values["mediaSessionId"] as? Int == 7)
        channel.media(channel.sent.last!.request, playing(one, at: 5, "PAUSED"))
        try await settle()
        engine.play()
        #expect(channel.types.last == "PLAY")
        engine.seek(to: 70)
        #expect(channel.sent.last?.values["currentTime"] as? Double == 70 && engine.position == 70)
        #expect(!events.contains(.paused) && !events.contains(.resumed))
    }

    @Test func fiveQuickPressesOfNextEndAtTheFifthSong() async throws {
        let one = song("a"), next = songs(8)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        events = []
        for _ in 0..<5 {
            engine.skipToNext()
            engine.play()
        }
        let jumps = channel.sent.filter { $0.type == "QUEUE_UPDATE" }
        #expect(jumps.compactMap { $0.values["currentItemId"] as? Int } == [2, 3, 4, 5, 6])
        channel.media(jumps[0].request, playing(next[0], 2, at: 3))
        channel.media(0, playing(next[1], 3, at: 3))
        channel.media(jumps[2].request, playing(next[2], 4, at: 3))
        try await settle()
        #expect(events.isEmpty && engine.position == 0)
        channel.media(jumps[4].request, playing(next[4], 6, at: 1))
        try await eventually { events == [.playing] }
        #expect(engine.position == 1)
    }

    @Test func theNextSongIsReachedBeforeItsNumberIsKnown() async throws {
        let one = song("a"), next = songs(2)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        engine.skipToNext()
        #expect(channel.types.last == "QUEUE_UPDATE" && channel.sent.last?.values["jump"] as? Int == 1)
    }

    @Test func aNextSongThatIsNotThereIsLoaded() async throws {
        let one = song("a"), next = songs(22)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        for _ in 0..<21 { engine.skipToNext() }
        engine.play()
        try await eventually { channel.last("QUEUE_LOAD")?.songs == ["n21"] }
        #expect(channel.last("QUEUE_LOAD")?.values["currentTime"] as? Double == 0)
    }

    // MARK: What the speaker does

    @Test func timeRunsOnlyWhileItPlays() async throws {
        let one = song("a")
        try await start(one, at: 10)
        time += 5
        #expect(engine.position == 15)
        channel.media(0, playing(one, at: 15, "BUFFERING"))
        try await eventually { events.last == .waiting }
        time += 5
        #expect(engine.position == 15)
        channel.media(0, playing(one, at: 16))
        try await eventually { events.last == .playing }
        time += 1000
        #expect(engine.position == 200)
    }

    @Test func theNextSongBeginsByItself() async throws {
        let one = song("a"), next = songs(3)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        channel.media(0, ["playerState": "IDLE", "idleReason": "FINISHED", "loadingItemId": 3])
        channel.media(0, playing(next[1], 3))
        try await eventually { events.contains(.started(next[1].id)) }
        // The rest of the list is still right.
        try engine.setUpcoming([next[2]])
        #expect(events.last == .playing && channel.last("QUEUE_REMOVE") == nil && !events.contains(.finished(one.id)))
    }

    @Test func theLastSongEnds() async throws {
        let one = song("a")
        try await start(one)
        channel.media(0, ["playerState": "IDLE", "idleReason": "FINISHED"])
        try await eventually { events.last == .finished(one.id) }
    }

    @Test func aSongItCannotPlayFails() async throws {
        let one = song("a")
        try await start(one, at: 30)
        channel.media(0, ["playerState": "IDLE", "idleReason": "ERROR"])
        try await eventually { events.last == .failed(one.id) }
        let two = song("b")
        try engine.load(two, at: 30)
        engine.play()
        try await eventually { channel.last("QUEUE_LOAD")?.songs == ["b"] }
        channel.say(["type": "LOAD_FAILED", "requestId": channel.last("QUEUE_LOAD")!.request], from: "t-s1", .media)
        try await eventually { events.last == .failed(two.id) }
    }

    @Test func aVoiceCanPauseAndGoOn() async throws {
        let one = song("a")
        try await start(one)
        channel.media(0, playing(one, at: 20, "PAUSED"))
        try await eventually { events.last == .paused }
        channel.media(0, playing(one, at: 20))
        try await eventually { events.suffix(2) == [.resumed, .playing] }
    }

    @Test func stoppedByVoiceItStartsAgainAtItsPlace() async throws {
        let one = song("a")
        try await start(one, at: 50)
        time += 10
        channel.media(0, ["playerState": "IDLE", "idleReason": "CANCELLED"])
        try await eventually { events.last == .paused }
        engine.play()
        try await eventually { channel.sent.filter { $0.type == "QUEUE_LOAD" }.count == 2 }
        #expect(channel.last("QUEUE_LOAD")?.values["currentTime"] as? Double == 60)
    }

    @Test func aRemovedSongThatStartsIsPassedOver() async throws {
        let one = song("a"), next = songs(2), gone = song("gone")
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        channel.media(0, playing(gone, 99))
        try await eventually { events.last == .started(next[0].id) }
        try await eventually { channel.last("QUEUE_LOAD")?.songs == ["n1"] }
    }

    // MARK: Losses

    @Test func noticesOthers() async throws {
        try await start(song("a"))
        channel.status(app: "SPOTIFY", session: "s2")
        try await eventually { losses == [.takenOver] }
        #expect(channel.isClosed)
    }

    @Test func noticesOthersInTheSamePlayer() async throws {
        try await start(song("a"))
        channel.media(0, ["playerState": "PLAYING", "currentItemId": 1, "media": ["contentId": "x"]], number: 8)
        try await eventually { losses == [.takenOver] }
    }

    @Test func noticesThatItWasClosed() async throws {
        try await start(song("a"))
        channel.status(app: "E8C28D3C", session: "s2", idle: true)
        try await eventually { losses == [.closed] }
    }

    @Test func aBrokenLineLeavesEverythingAsItIs() async throws {
        let one = song("a"), next = songs(2)
        try await start(one, at: 10, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        channel.breakDown()
        try await eventually { losses == [.connection] }
        #expect(engine.session == "s1")
        time += 20
        // Over a new line, it finds its music without loading it again.
        let new = FakeCastChannel()
        engine.connect(new, joining: engine.session)
        #expect(new.types == ["CONNECT", "GET_STATUS"])
        new.status(new.sent[1].request)
        try await eventually { new.types.suffix(2) == ["CONNECT", "GET_STATUS"] }
        new.media(new.sent.last!.request, playing(next[0], 2, at: 4))
        try await eventually { events.suffix(2) == [.started(next[0].id), .playing] }
        #expect(engine.position == 4 && new.last("QUEUE_LOAD") == nil && new.last("LAUNCH") == nil)
    }

    @Test func leavingFreesTheSpeaker() async throws {
        try await start(song("a"))
        engine.quit()
        #expect(channel.last("STOP")?.values["sessionId"] as? String == "s1" && channel.isClosed && losses.isEmpty)
    }

    // MARK: Heard from a Nest Mini

    /// Its answer to a jump is still about the song that it leaves.
    @Test func theAnswerToAQuickJumpIsAboutTheSongBefore() async throws {
        let one = song("a"), next = songs(4)
        try await start(one, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        func leaving(_ song: EngineSong?, _ number: Int) -> [String: Any] {
            var status: [String: Any] = ["playerState": "IDLE", "idleReason": "INTERRUPTED", "currentTime": 0, "currentItemId": number, "loadingItemId": number + 1]
            if let song { status["media"] = about(song) }
            return status
        }
        events = []
        engine.skipToNext()
        channel.media(channel.last("QUEUE_UPDATE")!.request, leaving(nil, 1))
        try await settle()
        engine.skipToNext()
        let second = channel.last("QUEUE_UPDATE")!.request
        channel.media(0, playing(next[0], 2))
        channel.media(second, leaving(next[0], 2))
        try await settle()
        engine.skipToNext()
        channel.media(0, playing(next[1], 3))
        channel.media(channel.last("QUEUE_UPDATE")!.request, leaving(next[1], 3))
        channel.media(0, playing(next[2], 4))
        try await eventually { events.contains(.playing) }
        #expect(!events.contains { if case .started = $0 { true } else { false } })
        #expect(channel.sent.filter { $0.type == "QUEUE_LOAD" }.count == 1)
    }

    // MARK: Asleep

    /// Three songs of 200 seconds, the first one at 50, and the app sleeps.
    private func sleep(_ seconds: Double) async throws -> (one: EngineSong, next: [EngineSong]) {
        let one = song("a"), next = songs(2)
        try await start(one, at: 50, next: next)
        try await eventually { channel.last("QUEUE_INSERT") != nil }
        try await acceptList(one, next)
        channel.media(0, playing(one, at: 50))
        try await settle()
        engine.tick()
        events = []
        time += seconds
        return (one, next)
    }

    @Test func tellsWhatWentByWhileAsleep() async throws {
        let (_, next) = try await sleep(380)
        engine.tick()
        #expect(channel.types.suffix(2) == ["GET_STATUS", "GET_STATUS"] && events.isEmpty)
        channel.media(channel.sent.last!.request, playing(next[1], 3, at: 30))
        try await eventually { events.last == .playing }
        let passed = [PassedSong(id: "a", ago: 430), PassedSong(id: "n1", ago: 230)]
        #expect(events == [.passed(passed, heard: 30), .started(next[1].id), .playing])
    }

    /// Behind the lock, iOS closes the line.
    @Test func whatWentByIsToldOverANewLineToo() async throws {
        let (_, next) = try await sleep(380)
        channel.breakDown()
        try await eventually { losses == [.connection] }
        let again = FakeCastChannel()
        engine.connect(again, joining: "s1")
        again.status(try #require(again.last("GET_STATUS")).request)
        try await eventually { again.types.suffix(2) == ["CONNECT", "GET_STATUS"] }
        again.media(again.last("GET_STATUS")!.request, playing(next[1], 3, at: 30))
        try await eventually { events.last == .playing }
        let passed = [PassedSong(id: "a", ago: 430), PassedSong(id: "n1", ago: 230)]
        #expect(events == [.passed(passed, heard: 30), .started(next[1].id), .playing])
    }

    @Test func songsThatWereSkippedAreNotTold() async throws {
        let (_, next) = try await sleep(60)
        channel.media(0, playing(next[1], 3, at: 30))
        try await eventually { events.last == .playing }
        #expect(events.first == .passed([], heard: 30))
    }

    @Test(arguments: ["idle", "empty", "closed"])
    func theQueueCanEndUnseen(way: String) async throws {
        let (_, next) = try await sleep(3600)
        engine.look()
        switch way {
        case "idle": channel.media(channel.sent.last!.request, ["playerState": "IDLE", "idleReason": "FINISHED"])
        case "empty": channel.say(["type": "MEDIA_STATUS", "requestId": channel.sent.last!.request, "status": [Any]()], from: "t-s1", .media)
        default: channel.status(app: nil)
        }
        try await eventually { events.last == .finished(next[1].id) }
        #expect(events.count == 3 && events[1] == .started(next[1].id))
        guard case .passed(let songs, 0) = events[0] else { Issue.record("\(events)"); return }
        #expect(songs.map(\.id) == ["a", "n1", "n2"])
        #expect(losses == (way == "closed" ? [.closed] : []))
    }

    @Test func aShortNapInTheSameSongIsNothing() async throws {
        let (one, _) = try await sleep(60)
        channel.media(0, playing(one, at: 110))
        try await eventually { events == [.playing] }
        #expect(engine.position == 110)
    }

    // MARK: Volume

    @Test func theVolumeIsSentRarelyAndEndsRight() async throws {
        try await start(song("a"))
        for level in stride(from: 0.1, through: 0.9, by: 0.1) { engine.setVolume(level) }
        #expect(channel.sent.filter { $0.type == "SET_VOLUME" }.count == 1)
        try await eventually { channel.sent.filter { $0.type == "SET_VOLUME" }.count == 2 }
        let level = (channel.last("SET_VOLUME")?.values["volume"] as? [String: Any])?["level"] as? Double
        #expect(level.map { abs($0 - 0.9) < 0.001 } == true)
        // What was reported before the last change does not move the slider back.
        channel.status(level: 0.1)
        try await settle()
        #expect((engine.volume ?? 0) > 0.8)
        channel.status(channel.last("SET_VOLUME")!.request, level: 0.88)
        try await eventually { engine.volume == 0.88 }
        channel.status(level: 0.3)
        try await eventually { engine.volume == 0.3 }
    }
}
