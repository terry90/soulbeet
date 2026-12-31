import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class PlayerServiceTests {
    private let core = FakeCore()
    private let engine = FakeEngine()
    private let store: SessionStore
    private let folder = URL.temporaryDirectory.appending(path: "PlayerServiceTests-\(UUID().uuidString)")
    private let session: SessionService
    private let sync: SyncService
    private let connection = Connection()
    private let player: PlayerService
    private let library: LibraryStore
    private let songs: [FfiTrack] = ["a", "b", "c", "d", "e"].map { .fake($0) }

    init() async throws {
        core.answers.songs = songs
        store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        _ = try store.load()
        let server = try #require(URL(string: "https://example.com"))
        let account = Account(server: server, userID: "u1", username: "alice")
        try store.save(SavedSession(account: account, token: "old", renewedAt: .now, isLeaving: false))
        let session = SessionService(store: store, cores: FakeCores(core), stepLimit: .milliseconds(200))
        self.session = session
        sync = SyncService(session: session, delay: .milliseconds(10))
        let library = LibraryStore { session.core }
        self.library = library
        player = PlayerService(
            session: session, sync: sync, library: library, connection: connection, engine: engine,
            stallLimit: .milliseconds(50))
        player.isDownloaded = { [core] in core.answers.files.contains($0) }
        await session.start()
    }

    isolated deinit {
        try? store.clear()
        try? FileManager.default.removeItem(at: folder)
    }

    private func eventually(_ condition: () -> Bool, _ line: SourceLocation = #_sourceLocation) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(engine.loaded) next \(engine.next?.name ?? "-") \(player.state)", sourceLocation: line)
    }

    @Test func playsTheTappedSongAndPreparesTheNext() async throws {
        await player.play(songs, at: 1, shuffled: false)
        #expect(engine.loaded == ["b/original"] && player.currentSong?.id == "b" && player.state == .playing)
        try await eventually { engine.next?.name == "c/original" }
    }

    /// The engine reports its place only twice a second, which is too rare for lyrics.
    @Test func knowsTheExactPlaceWhilePlaying() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.position = 12.3
        #expect(player.state == .playing && player.exactPosition == 12.3)
        player.pause()
        let paused = player.position
        engine.position = 50
        #expect(player.exactPosition == paused)
    }

    @Test func movesOnByItself() async throws {
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next != nil }
        engine.finish()
        #expect(player.currentSong?.id == "b" && engine.loaded == ["a/original"])
        try await eventually { engine.next?.name == "c/original" }
    }

    @Test func movesOnWhenTheNextSongWasNotReady() async throws {
        core.answers.delays = ["b": 200]
        await player.play(songs, at: 0, shuffled: false)
        engine.finish()
        #expect(player.state == .loading)
        try await eventually { engine.loaded == ["a/original", "b/original"] && player.state == .playing }
        #expect(player.currentSong?.id == "b")
    }

    @Test func aChangedQueuePreparesAnotherSong() async throws {
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next?.name == "b/original" }
        player.playNext([songs[4]])
        try await eventually { engine.next?.name == "e/original" }
        player.setRepeatMode(.one)
        try await eventually { engine.next?.name == "a/original" }
    }

    @Test func repeatingOneSongKeepsPlayingIt() async throws {
        await player.play([songs[0]], at: 0, shuffled: false)
        player.setRepeatMode(.one)
        for _ in 0..<3 {
            try await eventually { engine.next?.name == "a/original" }
            engine.finish()
            #expect(player.currentSong?.id == "a" && player.state == .playing)
        }
    }

    @Test func onlyTheLastOfQuickTapsPlays() async throws {
        core.answers.delays = ["a": 250, "b": 200, "c": 150, "d": 100, "e": 50]
        let taps = songs.indices.map { index in
            Task { await player.play(songs, at: index, shuffled: false) }
        }
        for tap in taps { await tap.value }
        try await Task.sleep(for: .milliseconds(100))
        #expect(engine.loaded == ["e/original"] && player.currentSong?.id == "e")
    }

    @Test func syncsOnceWhenTheMusicServerIsNotKnownYet() async throws {
        core.answers.sourceErrors = [.NotConfigured(field: "navidrome credentials")]
        await player.play(songs, at: 0, shuffled: false)
        #expect(engine.loaded == ["a/original"] && player.state == .playing && player.notice == nil)
        #expect(core.journal.all.filter { $0 == "sync" }.count == 1)
    }

    @Test func triesAFailedSongOnceAsMP3AtTheSamePlace() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.move(to: 42)
        engine.fail()
        try await eventually { engine.loaded == ["a/original", "a/mp3320"] }
        #expect(engine.starts.last == 42 && player.notice == nil)
    }

    @Test func thenSkipsItAndSaysSo() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.fail()
        try await eventually { engine.loaded.last == "a/mp3320" }
        engine.fail()
        try await eventually { engine.loaded.last == "b/original" }
        #expect(player.notice == "Skipped “Song a”. It could not be played." && player.state == .playing)
    }

    @Test func stopsAfterThreeSongsInARow() async throws {
        engine.playsAtOnce = false
        await player.play(songs, at: 0, shuffled: false)
        for song in ["a", "b", "c"] {
            try await eventually { engine.loaded.last == "\(song)/original" }
            engine.fail()
            try await eventually { engine.loaded.last == "\(song)/mp3320" }
            engine.fail()
        }
        try await eventually { player.state == .paused }
        try await Task.sleep(for: .milliseconds(50))
        #expect(engine.loaded.last == "c/mp3320")
        #expect(player.notice == "Playback stopped. Three songs in a row could not be played.")
    }

    @Test func aSongThatPlaysStartsTheCountAgain() async throws {
        for index in 0..<4 {
            engine.playsAtOnce = index == 2
            if index == 0 { await player.play(songs, at: 0, shuffled: false) }
            let song = songs[index].id
            try await eventually { engine.loaded.last == "\(song)/original" }
            engine.playsAtOnce = false
            engine.fail()
            try await eventually { engine.loaded.last == "\(song)/mp3320" }
            engine.fail()
        }
        try await eventually { engine.loaded.last == "e/original" }
    }

    @Test func aServerThatIsAwayPausesInsteadOfSkipping() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.move(to: 30)
        core.answers.syncs = [.failure(.Http(detail: ""))]
        engine.fail()
        try await eventually { engine.loaded.last == "a/mp3320" }
        engine.fail()
        try await eventually { player.state == .paused }
        #expect(player.currentSong?.id == "a" && player.notice == "Your server cannot be reached.")
        player.togglePlay()
        try await eventually { player.state == .playing }
        #expect(engine.loaded.last == "a/original" && engine.starts.last == 30)
    }

    @Test func withoutANetworkItPausesAtOnce() async throws {
        await player.play(songs, at: 0, shuffled: false)
        connection.update(isOnline: false, isLimited: false)
        engine.fail()
        try await eventually { player.state == .paused }
        #expect(engine.loaded == ["a/original"] && player.notice == "Your server cannot be reached.")
    }

    // MARK: Dropped songs

    @Test func droppingTheSongThatPlaysMovesOn() async throws {
        await player.play(songs, at: 0, shuffled: false)
        library.hidden = ["a", "b"]
        try await eventually { player.currentSong?.id == "c" && player.state == .playing }
        player.previous()
        #expect(player.currentSong?.id == "c" && player.queue.entries.count == 5)
        player.forget("a")
        #expect(player.queue.entries.map(\.songID) == ["b", "c", "d", "e"] && player.currentSong?.id == "c")
    }

    @Test func droppingTheNextSongPreparesAnother() async throws {
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next?.name == "b/original" }
        library.hidden = ["b"]
        try await eventually { engine.next?.name == "c/original" }
        #expect(player.currentSong?.id == "a" && engine.loaded == ["a/original"])
    }

    @Test func droppingAPausedSongStaysPaused() async throws {
        await player.play(songs, at: 0, shuffled: false)
        player.togglePlay()
        library.hidden = ["a"]
        try await eventually { player.currentSong?.id == "b" }
        try await Task.sleep(for: .milliseconds(50))
        #expect(player.state == .paused && !engine.isPlaying)
    }

    @Test func droppingTheOnlySongIsSilent() async throws {
        await player.play([songs[0]], at: 0, shuffled: false)
        library.hidden = ["a"]
        try await eventually { player.state == .paused && !engine.isPlaying }
        player.forget("a")
        #expect(player.state == .stopped && player.queue.current == nil)
    }

    @Test func showsAChangedHeart() async throws {
        await player.play(songs, at: 0, shuffled: false)
        core.answers.songs[0].starred = true
        library.changed()
        try await eventually { player.currentSong?.starred == true }
        #expect(player.state == .playing && engine.loaded == ["a/original"])
    }

    // MARK: Without a connection

    private func file(_ id: String) -> String { "Audio/\(FakeCore.fileName(id))" }
    private func goOffline() { connection.update(isOnline: false, isLimited: false) }

    @Test func playsAFileWithoutAConnection() async throws {
        core.answers.files = ["b"]
        goOffline()
        await player.play(songs, at: 1, shuffled: false)
        #expect(engine.loaded == [file("b")] && player.state == .playing)
        #expect(core.journal.all.contains("file b offline"))
    }

    @Test func prefersTheFileWithAConnection() async throws {
        core.answers.files = ["a"]
        await player.play(songs, at: 0, shuffled: false)
        #expect(engine.loaded == [file("a")])
        try await eventually { engine.next?.name == "b/original" }
    }

    @Test func passesOverSongsThatAreNotHereWhenOffline() async throws {
        core.answers.files = ["a", "c", "e"]
        goOffline()
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next?.name == file("c") }
        engine.finish()
        #expect(player.currentSong?.id == "c")
        player.next()
        try await eventually { player.currentSong?.id == "e" && player.state == .playing }
        engine.move(to: 1)
        player.previous()
        try await eventually { player.currentSong?.id == "c" && player.state == .playing }
        #expect(player.queue.entries.count == 5 && player.notice == nil)
    }

    @Test func aConnectionThatDropsContinuesWithDownloads() async throws {
        core.answers.files = ["c"]
        await player.play(songs, at: 0, shuffled: false)
        goOffline()
        engine.fail()
        try await eventually { engine.loaded == ["a/original", file("c")] && player.state == .playing }
        #expect(player.currentSong?.id == "c" && player.notice == "Offline. Playing what is on your iPhone.")
    }

    /// iOS can wait for a lost connection for minutes before it reports an error.
    @Test func aSongThatStallsOfflineContinuesWithDownloads() async throws {
        core.answers.files = ["c"]
        await player.play(songs, at: 0, shuffled: false)
        engine.onEvent?(.waiting)
        try await Task.sleep(for: .milliseconds(150))
        #expect(player.currentSong?.id == "a" && player.state == .loading)
        goOffline()
        try await eventually { player.currentSong?.id == "c" && player.state == .playing }
    }

    @Test func aStallWithoutDownloadsWaitsForTheConnection() async throws {
        await player.play(songs, at: 0, shuffled: false)
        goOffline()
        engine.onEvent?(.waiting)
        try await Task.sleep(for: .milliseconds(150))
        #expect(player.currentSong?.id == "a" && player.state == .loading)
    }

    @Test func aSongThatArrivedMeanwhileGoesOnFromTheFile() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.move(to: 42)
        core.answers.files = ["a", "c"]
        goOffline()
        engine.fail()
        try await eventually { engine.loaded.last == file("a") }
        #expect(engine.starts.last == 42 && player.currentSong?.id == "a")
    }

    @Test func aPausedSongStaysWhenTheConnectionDrops() async throws {
        core.answers.files = ["c"]
        await player.play(songs, at: 0, shuffled: false)
        player.togglePlay()
        goOffline()
        engine.fail()
        try await Task.sleep(for: .milliseconds(50))
        #expect(player.currentSong?.id == "a" && player.state == .paused)
        // Then the listener wants music.
        player.togglePlay()
        core.answers.sourceErrors = [.Offline(detail: "")]
        try await eventually { player.currentSong?.id == "c" && player.state == .playing }
    }

    @Test func aServerThatIsAwayAlsoPlaysDownloads() async throws {
        core.answers.files = ["c"]
        core.answers.syncs = [.failure(.Http(detail: ""))]
        await player.play(songs, at: 0, shuffled: false)
        engine.fail()
        try await eventually { engine.loaded.last == "a/mp3320" }
        engine.fail()
        try await eventually { player.currentSong?.id == "c" && player.state == .playing }
        #expect(connection.isOnline && player.isOffline)
    }

    /// The network is fine, so a stream would go on using it.
    @Test func offlineOnlyStopsAStream() async throws {
        core.answers.files = ["c"]
        await player.play(songs, at: 0, shuffled: false)
        connection.settings.isOfflineOnly = true
        try await eventually { engine.loaded == ["a/original", file("c")] && player.state == .playing }
        #expect(player.notice == "Offline. Playing what is on your iPhone.")
    }

    @Test func offlineOnlyLeavesAFilePlaying() async throws {
        core.answers.files = ["a"]
        await player.play(songs, at: 0, shuffled: false)
        connection.settings.isOfflineOnly = true
        try await Task.sleep(for: .milliseconds(80))
        #expect(engine.loaded == [file("a")] && engine.isPlaying && player.state == .playing)
    }

    @Test func offlineOnlyWithoutDownloadsKeepsThePlace() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.move(to: 42)
        connection.settings.isOfflineOnly = true
        try await eventually { player.state == .paused }
        #expect(player.currentSong?.id == "a" && player.position == 42 && engine.currentID == nil)
        #expect(player.notice == "Offline Only is on, and this music is not on your iPhone.")
        connection.settings.isOfflineOnly = false
        player.togglePlay()
        try await eventually { engine.loaded.count == 2 && player.state == .playing }
        #expect(engine.starts.last == 42)
    }

    @Test func offlineOnlyUnloadsAPausedStreamQuietly() async throws {
        core.answers.files = ["c"]
        await player.play(songs, at: 0, shuffled: false)
        player.togglePlay()
        connection.settings.isOfflineOnly = true
        try await eventually { engine.currentID == nil }
        #expect(player.currentSong?.id == "a" && player.state == .paused && player.notice == nil)
    }

    @Test func theRestOfTheQueueWaitsForTheConnection() async throws {
        core.answers.files = ["a"]
        goOffline()
        await player.play(songs, at: 0, shuffled: false)
        engine.finish()
        #expect(player.currentSong?.id == "b" && player.state == .paused)
        #expect(player.notice == "The rest of the queue is not on your iPhone.")
        connection.update(isOnline: true, isLimited: false)
        player.togglePlay()
        try await eventually { engine.loaded.last == "b/original" && player.state == .playing }
    }

    @Test func aDamagedFileIsStreamedOnce() async throws {
        core.answers.files = ["a"]
        await player.play(songs, at: 0, shuffled: false)
        engine.fail()
        try await eventually { engine.loaded == [file("a"), "a/mp3320"] }
        #expect(player.notice == nil)
    }

    @Test func aDamagedFileIsSkippedOffline() async throws {
        core.answers.files = ["a", "c"]
        goOffline()
        await player.play(songs, at: 0, shuffled: false)
        engine.fail()
        try await eventually { engine.loaded == [file("a"), file("c")] }
        #expect(player.notice == "Skipped “Song a”. It could not be played.")
    }

    @Test func onlyDamagedFilesStopAfterThree() async throws {
        core.answers.files = ["a", "b"]
        goOffline()
        engine.playsAtOnce = false
        player.setRepeatMode(.all)
        await player.play(songs, at: 0, shuffled: false)
        for count in 1...3 {
            try await eventually { engine.loaded.count == count }
            engine.fail()
        }
        try await eventually { player.state == .paused }
        #expect(engine.loaded.count == 3)
    }

    @Test func preparesAgainWhenTheConnectionChanges() async throws {
        core.answers.files = ["c"]
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next?.name == "b/original" }
        goOffline()
        try await eventually { engine.next?.name == file("c") }
        connection.update(isOnline: true, isLimited: false)
        try await eventually { engine.next?.name == "b/original" }
        // Loaded as a stream, and by now it is here.
        core.answers.files = ["b"]
        goOffline()
        try await eventually { engine.next?.name == file("b") }
    }

    @Test func aTappedPlaceInTheQueueThatIsNotHereStays() async throws {
        core.answers.files = ["a"]
        goOffline()
        await player.play(songs, at: 0, shuffled: false)
        player.jump(to: player.queue.entries[1].id)
        #expect(player.currentSong?.id == "a" && player.notice == "This song is not on your iPhone.")
    }

    @Test func anEndedSessionPausesAndAsksToSignIn() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.fail()
        try await eventually { engine.loaded.last == "a/mp3320" }
        session.sessionEnded()
        engine.fail()
        try await eventually { player.state == .paused }
        #expect(player.currentSong?.id == "a" && player.notice == "Sign in again to keep listening.")
    }

    @Test func aNextSongThatFailsEarlyIsPreparedAsMP3() async throws {
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next?.name == "b/original" }
        engine.onEvent?(.failed(try #require(engine.next?.id)))
        try await eventually { engine.next?.name == "b/mp3320" }
        #expect(player.currentSong?.id == "a" && player.state == .playing)
    }

    @Test func previousRestartsAfterThreeSeconds() async throws {
        await player.play(songs, at: 1, shuffled: false)
        engine.move(to: 4)
        player.previous()
        #expect(engine.seeks == [0] && player.currentSong?.id == "b")
        engine.move(to: 2)
        player.previous()
        try await eventually { engine.loaded.last == "a/original" }
    }

    /// Whoever asks for another song wants to hear it.
    @Test func anotherSongPlaysAfterAPause() async throws {
        await player.play(songs, at: 1, shuffled: false)
        try await eventually { engine.next?.name == "c/original" }
        player.pause()
        player.next()
        #expect(player.currentSong?.id == "c" && player.state == .playing && engine.isPlaying)
        try await eventually { engine.next?.name == "d/original" }
        engine.onEvent?(.paused)
        #expect(player.wasStoppedBySystem)
        player.previous()
        try await eventually { engine.loaded.last == "b/original" && player.state == .playing && engine.isPlaying }
        #expect(!player.wasStoppedBySystem)
    }

    @Test func previousPlaysARestartedSongAfterAPause() async throws {
        await player.play(songs, at: 1, shuffled: false)
        engine.move(to: 40)
        player.pause()
        player.previous()
        #expect(player.currentSong?.id == "b" && engine.seeks == [0] && player.state == .playing && engine.isPlaying)
    }

    @Test func aSongHiddenWhilePausedDoesNotStartTheNext() async throws {
        await player.play(songs, at: 0, shuffled: false)
        player.pause()
        library.hidden = ["a"]
        try await eventually { player.currentSong?.id == "b" && engine.loaded.last == "b/original" }
        #expect(player.state == .paused && !engine.isPlaying)
    }

    @Test func nextUsesThePreparedSong() async throws {
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next != nil }
        player.next()
        #expect(player.currentSong?.id == "b" && engine.loaded == ["a/original"])
        try await eventually { engine.next?.name == "c/original" }
    }

    @Test func theEndReturnsToTheFirstSongPaused() async throws {
        await player.play([songs[0], songs[1]], at: 1, shuffled: false)
        engine.finish()
        #expect(player.state == .paused && player.currentSong?.id == "a" && player.position == 0)
        player.togglePlay()
        try await eventually { engine.loaded.last == "a/original" && player.state == .playing }
    }

    @Test func dropsMissingSongsButFinishesTheCurrentOne() async throws {
        await player.play(songs, at: 0, shuffled: false)
        core.answers.songs = [songs[2], songs[3]]
        await player.libraryChanged()
        #expect(player.queue.entries.map(\.songID) == ["a", "c", "d"] && player.currentSong?.id == "a")
        #expect(player.state == .playing)
        try await eventually { engine.next?.name == "c/original" }
    }

    // MARK: An error that comes too late

    /// From the first song to the second.
    private let ways: [(name: String, leave: @MainActor (PlayerService) -> Void)] = [
        ("next", { $0.next() }), ("tap", { $0.jump(to: $0.queue.entries[1].id) }),
        ("remove", { $0.remove($0.queue.entries[0].id) }),
    ]

    @Test func theErrorOfASongThatWasLeftTakesNothingFromTheNextOne() async throws {
        engine.playsAtOnce = false
        for way in ways {
            for last in ["a/original", "a/mp3320"] {
                await player.play(songs, at: 0, shuffled: false)
                if last == "a/mp3320" { engine.fail() }
                try await eventually { engine.loaded.last == last }
                way.leave(player)
                engine.fail()
                try await eventually { engine.loaded.last == "b/original" }
                // Long enough for the sync that must not come.
                try await Task.sleep(for: .milliseconds(50))
                #expect(engine.loaded.suffix(2) == [last, "b/original"], "\(way.name)")
                #expect(player.currentSong?.id == "b" && player.notice == nil, "\(way.name), \(last)")
            }
        }
    }

    /// The error came first, and the song was left before the player went on.
    @Test func offlineASongThatWasLeftAfterItsErrorTakesNothingFromTheNextOne() async throws {
        engine.playsAtOnce = false
        core.answers.files = ["b", "c"]
        for way in ways {
            connection.update(isOnline: true, isLimited: false)
            await player.play(songs, at: 0, shuffled: false)
            goOffline()
            engine.fail()
            way.leave(player)
            try await eventually { engine.loaded.last == file("b") }
            try await Task.sleep(for: .milliseconds(50))
            #expect(engine.loaded.suffix(2) == ["a/original", file("b")], "\(way.name)")
            #expect(player.currentSong?.id == "b" && player.notice == nil, "\(way.name)")
        }
    }

    @Test func theErrorOfTheOldQueueTakesNothingFromTheNewOne() async throws {
        engine.playsAtOnce = false
        await player.play(songs, at: 0, shuffled: false)
        engine.fail()
        try await eventually { engine.loaded.last == "a/mp3320" }
        let tap = Task { await player.play(songs, at: 2, shuffled: false) }
        engine.fail()
        await tap.value
        try await Task.sleep(for: .milliseconds(50))
        #expect(engine.loaded == ["a/original", "a/mp3320", "c/original"])
        #expect(player.currentSong?.id == "c" && player.notice == nil)
    }

    /// The engine went on by itself while the sync after the error still ran.
    @Test func aPreparedSongThatBeganAfterAnErrorGoesOn() async throws {
        await player.play(songs, at: 0, shuffled: false)
        engine.fail()
        try await eventually { engine.loaded.last == "a/mp3320" && engine.next?.name == "b/original" }
        core.answers.holdsSync = true
        engine.fail()
        try await eventually { core.journal.all.contains("sync") }
        engine.pass(1)
        core.answers.holdsSync = false
        try await eventually { sync.lastSync != nil }
        try await Task.sleep(for: .milliseconds(50))
        #expect(engine.loaded == ["a/original", "a/mp3320"] && player.state == .playing)
        #expect(player.currentSong?.id == "b" && player.notice == nil)
    }

    @Test func aTapWinsOverASongThatEndsInTheSameMoment() async throws {
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next?.name == "b/original" }
        player.jump(to: player.queue.entries[3].id)
        engine.finish()
        try await eventually { engine.loaded.last == "d/original" && player.state == .playing }
        #expect(engine.loaded == ["a/original", "d/original"] && player.currentSong?.id == "d")
    }

    @Test func aPressRightAfterATapIsForTheTappedSong() async throws {
        await player.play(songs, at: 0, shuffled: false)
        player.pause()
        player.jump(to: player.queue.entries[2].id)
        player.togglePlay()
        #expect(player.state == .loading && !engine.isPlaying)
        try await eventually { player.state == .playing }
        #expect(engine.loaded == ["a/original", "c/original"])
        player.jump(to: player.queue.entries[4].id)
        player.togglePlay()
        try await eventually { engine.loaded.last == "e/original" }
        #expect(player.state == .paused && !engine.isPlaying)
    }

    // MARK: A pause for a preview

    @Test func onlyAPauseOfTheListenerIsSharedDuringAPreview() async throws {
        await player.play(songs, at: 0, shuffled: false)
        #expect(player.canShareSong)
        player.hold()
        #expect(player.state == .paused && player.isHeld && !player.canShareSong)
        player.letGo()
        #expect(player.state == .playing && !player.isHeld && player.canShareSong)
        player.hold()
        player.pause()
        #expect(player.state == .paused && !player.isHeld && player.canShareSong)
        player.letGo()
        #expect(player.state == .paused)
        player.resume()
        player.hold()
        player.pauseForSystem()
        #expect(player.state == .paused && !player.isHeld && !player.canShareSong)
        // A pause from before the preview counts no more once the music went on.
        player.resume()
        player.pause()
        player.hold()
        #expect(!player.isHeld && player.canShareSong)
    }

    @Test func aSongThatStillLoadsWaitsForThePreviewToo() async throws {
        engine.playsAtOnce = false
        await player.play(songs, at: 0, shuffled: false)
        #expect(player.state == .loading)
        player.hold()
        engine.onEvent?(.playing)
        #expect(player.state == .paused && !engine.isPlaying)
        engine.playsAtOnce = true
        player.letGo()
        #expect(player.state == .playing && engine.isPlaying)
    }

    @Test func aSongThatIsDroppedDuringAPreviewLetsTheNextOnePlayAfterIt() async throws {
        await player.play(songs, at: 1, shuffled: false)
        player.hold()
        library.hidden = ["b"]
        try await eventually { engine.loaded.last == "c/original" }
        #expect(player.state == .paused && player.isHeld && player.position == 0)
        player.letGo()
        #expect(player.state == .playing && player.currentSong?.id == "c")
    }

    @Test func aQueueThatEndsDuringAPreviewDoesNotStartAgain() async throws {
        await player.play(songs, at: 4, shuffled: false)
        player.hold()
        library.hidden = ["e"]
        try await eventually { player.currentSong?.id == "a" }
        player.letGo()
        #expect(player.state == .paused)
    }

    @Test func pausingWhileLoadingStaysPaused() async throws {
        core.answers.delays = ["a": 100]
        let start = Task { await player.play(songs, at: 0, shuffled: false) }
        try await eventually { player.state == .loading }
        player.togglePlay()
        await start.value
        #expect(player.state == .paused && !engine.isPlaying)
    }

    @Test func musicKeepsTheLiveConnection() async throws {
        #expect(!sync.isPlaying)
        await player.play(songs, at: 0, shuffled: false)
        #expect(sync.isPlaying)
        player.togglePlay()
        #expect(!sync.isPlaying)
    }

    @Test func closingForgetsEverything() async throws {
        await player.play(songs, at: 0, shuffled: false)
        player.close()
        #expect(player.state == .stopped && player.queue.entries.isEmpty && player.currentSong == nil)
        #expect(!engine.isPlaying && engine.currentID == nil)
    }

    @Test func onMobileDataLargeSongsAreConverted() async throws {
        connection.update(isOnline: true, isLimited: true)
        await player.play([.fake("big", suffix: "flac", bitRate: 900, isLossless: true)], at: 0, shuffled: false)
        #expect(engine.loaded == ["big/mp3320"])
        connection.settings.mobileQuality = .original
        await player.play([.fake("big", suffix: "flac", bitRate: 900, isLossless: true)], at: 0, shuffled: false)
        #expect(engine.loaded == ["big/mp3320", "big/original"])
    }

    @Test func wiFiHasItsOwnQuality() async throws {
        connection.settings.mobileQuality = .low
        let big = [FfiTrack.fake("big", suffix: "flac", bitRate: 900, isLossless: true)]
        await player.play(big, at: 0, shuffled: false)
        connection.settings.wifiQuality = .medium
        await player.play(big, at: 0, shuffled: false)
        #expect(engine.loaded == ["big/original", "big/mp3192"])
    }

    private func arriving(at index: Int) -> PlayQueue {
        PlayQueue(arriving: ["c", "d", "e"], at: index, shuffled: false, repeatMode: .all)
    }

    @Test func loadsPausedMusicOverTheOwnQueue() async throws {
        await player.play(songs, at: 0, shuffled: false)
        player.load(arriving(at: 1), songs: songs, position: 73, isPlaying: false)
        #expect(player.currentSong?.id == "d" && player.state == .paused && player.position == 73)
        #expect(!engine.isPlaying && player.queue.repeatMode == .all && player.source == nil)
        try await Task.sleep(for: .milliseconds(50))
        #expect(engine.loaded == ["a/original"])
        player.resume()
        try await eventually { engine.loaded.last == "d/original" && engine.starts.last == 73 && player.state == .playing }
    }

    @Test func loadsPlayingMusicAtItsPlace() async throws {
        player.load(arriving(at: 1), songs: songs, position: 73, isPlaying: true)
        #expect(player.state == .loading)
        try await eventually { player.state == .playing }
        #expect(engine.loaded == ["d/original"] && engine.starts == [73] && player.position == 73)
    }

    @Test func pausingWhileItLoadsKeepsItSilent() async throws {
        player.load(arriving(at: 0), songs: songs, position: 5, isPlaying: true)
        player.pause()
        try await Task.sleep(for: .milliseconds(50))
        #expect(player.state == .paused && !engine.isPlaying && player.position == 5)
    }

    @Test func replacingWhatFollowsPreparesTheNewNext() async throws {
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { engine.next?.name == "b/original" }
        player.replaceUpcoming([songs[3]])
        try await eventually { engine.next?.name == "d/original" }
        #expect(player.queue.entries.map(\.songID) == ["a", "d"] && player.state == .playing)
        player.replaceUpcoming([])
        #expect(player.queue.entries.map(\.songID) == ["a"] && engine.next == nil && player.state == .playing)
    }

    // MARK: More than one song ahead

    private var ahead: [String] { engine.upcoming.map { String($0.name.prefix(1)) } }

    @Test func handsOverAsManySongsAsTheEngineWants() async throws {
        engine.ahead = 3
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { ahead == ["b", "c", "d"] }
        #expect(engine.places == [1, 2, 3])
        engine.pass(1)
        #expect(player.currentSong?.id == "b")
        try await eventually { ahead == ["c", "d", "e"] }
        #expect(engine.loaded == ["a/original"])
    }

    @Test func songsThatWentByUnseenAreBehind() async throws {
        engine.ahead = 3
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { ahead.count == 3 }
        engine.pass(3)
        #expect(player.currentSong?.id == "d" && player.state == .playing)
        try await eventually { ahead == ["e"] }
        #expect(engine.loaded == ["a/original"])
    }

    @Test func aChangedQueueKeepsTheSongThatPlays() async throws {
        engine.ahead = 3
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { ahead.count == 3 }
        let first = engine.upcoming[0].id
        player.remove(player.queue.entries[2].id)
        // The removed song and what came after it are gone at once.
        #expect(ahead == ["b"])
        try await eventually { ahead == ["b", "d", "e"] }
        #expect(engine.upcoming[0].id == first)
        player.setShuffled(true)
        let order = player.queue.entries.dropFirst().map(\.songID)
        try await eventually { ahead == order }
        #expect(engine.loaded == ["a/original"] && player.currentSong?.id == "a" && player.state == .playing)
    }

    @Test func quickPressesOfNextStayInOrder() async throws {
        engine.ahead = 3
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { ahead.count == 3 }
        player.next()
        player.next()
        player.next()
        #expect(player.currentSong?.id == "d" && engine.loaded == ["a/original"])
        try await eventually { ahead == ["e"] }
    }

    @Test func aSongAheadThatFailsComesInAnotherWay() async throws {
        engine.ahead = 3
        await player.play(songs, at: 0, shuffled: false)
        try await eventually { ahead.count == 3 }
        engine.onEvent?(.failed(engine.upcoming[1].id))
        try await eventually { engine.upcoming.map(\.name) == ["b/original", "c/mp3320", "d/original"] }
        engine.onEvent?(.failed(engine.upcoming[1].id))
        #expect(ahead == ["b"])
    }

    @Test func repeatingOneSongFillsTheList() async throws {
        engine.ahead = 3
        await player.play(songs, at: 1, shuffled: false)
        player.setRepeatMode(.one)
        try await eventually { ahead == ["b", "b", "b"] }
        #expect(Set(engine.upcoming.map(\.id)).count == 3)
        engine.pass(1)
        #expect(player.currentSong?.id == "b" && player.position == 0)
        try await eventually { ahead == ["b", "b", "b"] }
    }

    // MARK: Clear Next

    private var order: [String] { player.queue.entries.map(\.songID) }

    @Test func clearingKeepsThePlayingSong() async throws {
        await player.play(songs, at: 2, shuffled: false)
        try await eventually { engine.next?.name == "d/original" }
        player.clearNext()
        #expect(order == ["a", "b", "c"] && player.cleared == 2 && player.state == .playing && engine.loaded == ["c/original"])
        try await eventually { engine.next == nil }
        // Nothing is left to clear, and Undo stays.
        player.clearNext()
        #expect(player.cleared == 2)
        player.undoClear()
        #expect(order == ["a", "b", "c", "d", "e"] && player.cleared == nil && player.currentSong?.id == "c")
        try await eventually { engine.next?.name == "d/original" }
    }

    @Test func undoBringsAShuffledQueueBack() async {
        await player.play(songs, at: 1, shuffled: false)
        player.setShuffled(true)
        let shuffled = order
        player.clearNext()
        #expect(order == ["b"] && player.cleared == 4)
        player.undoClear()
        #expect(order == shuffled)
        player.setShuffled(false)
        #expect(order == ["a", "b", "c", "d", "e"])
    }

    @Test func undoAfterTheSongMovedOn() async {
        await player.play(songs, at: 1, shuffled: false)
        player.clearNext()
        player.setRepeatMode(.all)
        player.previous()
        #expect(player.currentSong?.id == "a")
        player.undoClear()
        #expect(player.currentSong?.id == "a" && order == ["a", "b", "c", "d", "e"] && player.queue.repeatMode == .all)
    }

    @Test func anotherChangeEndsUndo() async {
        await player.play(songs, at: 1, shuffled: false)
        let changes: [@MainActor (PlayerService) -> Void] = [
            { $0.addToQueue([.fake("e")]) }, { $0.setShuffled(true) }, { $0.remove($0.queue.entries[0].id) }, { $0.close() },
        ]
        for change in changes {
            await player.play(songs, at: 1, shuffled: false)
            player.clearNext()
            #expect(player.cleared == 3)
            change(player)
            #expect(player.cleared == nil)
            let now = order
            player.undoClear()
            #expect(order == now)
        }
    }

    @Test func undoIsThereForAShortTime() async throws {
        let player = PlayerService(
            session: session, sync: sync, library: library, connection: connection, engine: engine, undoTime: .milliseconds(50))
        await player.play(songs, at: 0, shuffled: false)
        player.clearNext()
        #expect(player.cleared == 4)
        try await eventually { player.cleared == nil }
        #expect(player.queue.entries.count == 1)
    }

    @Test func theWholeQueueCanBeSaved() async {
        await player.play([songs[2], songs[0], songs[2]], at: 1, shuffled: false)
        #expect(player.queuedSongs.map(\.id) == ["c", "a", "c"])
    }
}
