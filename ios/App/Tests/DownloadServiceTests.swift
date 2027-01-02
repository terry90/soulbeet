import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class DownloadServiceTests {
    private let core = FakeCore()
    private let store: SessionStore
    private let folder = URL.temporaryDirectory.appending(path: "DownloadServiceTests-\(UUID().uuidString)")
    private let session: SessionService
    private let connection = Connection()
    private let defaults: UserDefaults
    private let downloads: DownloadService
    private var space: Int64 = 50_000_000_000
    private var today = Date(timeIntervalSince1970: 1_800_000_000)
    private let album = FfiPinTarget.album(id: "x")

    init() async throws {
        core.answers.songs = ["a", "b", "c"].map { .fake($0) }
        core.answers.members = [album: ["a", "b"]]
        store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        defaults = try #require(UserDefaults(suiteName: folder.lastPathComponent))
        _ = try store.load()
        let server = try #require(URL(string: "https://example.com"))
        let account = Account(server: server, userID: "u1", username: "alice")
        try store.save(SavedSession(account: account, token: "old", renewedAt: .now, isLeaving: false))
        let session = SessionService(
            store: store, cores: FakeCores(core),
            client: { _ in SignInClient(server: server, configuration: StubServer.configuration) },
            stepLimit: .milliseconds(100))
        self.session = session
        weak var owner: DownloadServiceTests?
        downloads = DownloadService(
            session: session, connection: connection, library: LibraryStore { session.core }, defaults: defaults,
            freeSpace: { owner?.space ?? 0 }, now: { owner?.today ?? .now })
        owner = self
        // The order is easier to see this way.
        connection.settings.concurrentDownloads = 1
        session.beforeClosing = { [downloads] in downloads.stop() }
        await session.start()
        try await session.connect()
    }

    isolated deinit {
        try? store.clear()
        defaults.removePersistentDomain(forName: folder.lastPathComponent)
        try? FileManager.default.removeItem(at: folder)
    }

    private var asked: [String] { core.journal.all.filter { $0.hasPrefix("download ") } }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(core.journal.all) \(downloads.collections)", sourceLocation: line)
    }

    /// Long enough for anything that should not happen.
    private func aMoment() async throws { try await Task.sleep(for: .milliseconds(80)) }

    @Test func downloadsAnAlbumOneSongAfterTheOther() async throws {
        core.answers.holdsDownloads = true
        try await downloads.download(album)
        try await eventually { downloads.collections[album] == .loading(done: 0, of: 2) }
        #expect(asked == ["download a original false"])
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections[album] == .complete }
        #expect(asked == ["download a original false", "download b original false"])
        #expect(downloads.songIDs == ["a", "b"] && downloads.stats?.totalAudioBytes == 2 && downloads.pause == nil)
    }

    // MARK: Several at once

    /// Songs that begin together can reach the core in any order.
    private func original(_ ids: String...) -> [String] { ids.map { "download \($0) original false" } }
    private var loading: [String] { downloads.loading.map(\.song.id) }

    @Test(arguments: 1...4) func loadsAsManySongsAtOnceAsChosen(count: Int) async throws {
        let ids = ["a", "b", "c", "d", "e", "f"]
        core.answers.songs = ids.map { .fake($0) }
        core.answers.members = [album: ids]
        core.answers.holdsDownloads = true
        connection.settings.concurrentDownloads = count
        try await downloads.download(album)
        try await eventually { asked.count == count }
        try await aMoment()
        #expect(asked.count == count && loading == Array(ids.prefix(count)))
        #expect(downloads.collections[album] == .loading(done: 0, of: 6))
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections[album] == .complete }
        #expect(asked.count == 6 && Set(asked).count == 6 && loading.isEmpty)
    }

    @Test func aSongThatIsDoneMakesRoomForTheNext() async throws {
        core.answers.members = [album: ["a", "b", "c"]]
        core.answers.heldSongs = ["a", "c"]
        connection.settings.concurrentDownloads = 2
        try await downloads.download(album)
        try await eventually { asked.sorted() == original("a", "b", "c") && loading == ["a", "c"] }
        core.answers.heldSongs = []
        try await eventually { downloads.collections[album] == .complete }
    }

    @Test func anotherNumberAppliesAtOnce() async throws {
        core.answers.members = [album: ["a", "b", "c"]]
        core.answers.holdsDownloads = true
        try await downloads.download(album)
        try await eventually { asked.sorted() == original("a") }
        connection.settings.concurrentDownloads = 3
        try await eventually { asked.sorted() == original("a", "b", "c") }
        connection.settings.concurrentDownloads = 1
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections[album] == .complete }
    }

    @Test func aSongInTwoDownloadsLoadsOnce() async throws {
        let playlist = FfiPinTarget.playlist(id: "p")
        core.answers.members[playlist] = ["b", "a", "c"]
        connection.update(isOnline: false, isLimited: false)
        try await downloads.download(album)
        try await downloads.download(playlist)
        core.answers.holdsDownloads = true
        connection.settings.concurrentDownloads = 4
        connection.update(isOnline: true, isLimited: false)
        try await eventually { asked.count == 3 }
        try await aMoment()
        #expect(asked.sorted() == original("a", "b", "c"))
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections == [album: .complete, playlist: .complete] }
        #expect(asked.count == 3)
    }

    /// The others finish, but nothing new begins, and the user is told why.
    @Test func aServerThatIsAwayStopsAllOfThem() async throws {
        core.answers.members = [album: ["a", "b", "c"]]
        core.answers.downloadErrors = ["a": [.Offline(detail: "")]]
        core.answers.heldSongs = ["b"]
        connection.settings.concurrentDownloads = 2
        try await downloads.download(album)
        try await eventually { asked.sorted() == original("a", "b") && loading == ["b"] }
        try await aMoment()
        core.answers.heldSongs = []
        try await eventually { downloads.pause == .offline && loading.isEmpty }
        #expect(asked.sorted() == original("a", "b") && downloads.songIDs == ["b"])
        await downloads.refresh()
        try await eventually { downloads.collections[album] == .complete }
        #expect(downloads.pause == nil)
    }

    @Test func allSongsThatBrokeOffInTheBackgroundAreTriedAgain() async throws {
        core.answers.holdsDownloads = true
        core.answers.downloadErrors = ["a": [.Http(detail: "")], "b": [.Http(detail: "")]]
        connection.settings.concurrentDownloads = 2
        try await downloads.download(album)
        try await eventually { asked.count == 2 }
        downloads.screenChanged(isOnScreen: false)
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections[album] == .complete }
    }

    @Test func removingOneDownloadLeavesTheOthersLoading() async throws {
        let song = FfiPinTarget.track(id: "c")
        core.answers.members[song] = ["c"]
        core.answers.holdsDownloads = true
        connection.settings.concurrentDownloads = 3
        connection.update(isOnline: false, isLimited: false)
        try await downloads.download(album)
        try await downloads.download(song)
        connection.update(isOnline: true, isLimited: false)
        try await eventually { asked.count == 3 }
        try await downloads.remove(album)
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections == [song: .complete] && loading.isEmpty }
        #expect(downloads.songIDs == ["c"] && core.answers.files == ["c"])
    }

    /// Wi-Fi can end while favorites load.
    @Test func favoritesStopWithTheWiFi() async throws {
        core.answers.members[.starred] = ["a", "b"]
        core.answers.holdsDownloads = true
        downloads.usesMobileData = true
        try await downloads.setKeeps(.starred, true)
        try await eventually { asked.sorted() == original("a") }
        connection.update(isOnline: true, isLimited: true)
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections[.starred] == .waiting(missing: 1) }
        try await aMoment()
        #expect(asked.sorted() == original("a"))
    }

    @Test func aClosedLibraryShowsNothingLoading() async throws {
        core.answers.holdsDownloads = true
        connection.settings.concurrentDownloads = 2
        try await downloads.download(album)
        try await eventually { loading.count == 2 }
        downloads.stop()
        #expect(loading.isEmpty)
        core.answers.holdsDownloads = false
    }

    // MARK: What Activity shows

    @Test func tellsWhatWaitsAndWhatFailed() async throws {
        let playlist = FfiPinTarget.playlist(id: "p")
        core.answers.songs = ["a", "b", "c", "d"].map { .fake($0) }
        core.answers.members = [album: ["a", "b", "c"], playlist: ["b", "d"]]
        core.answers.pins = [album]
        core.answers.paused = ["c"]
        core.answers.holdsDownloads = true
        await downloads.refresh()
        try await eventually { loading == ["a"] }
        core.answers.pins = [playlist, album]
        var line = await downloads.line(most: 50)
        #expect(line.waiting.map(\.id) == ["b", "d"] && line.waitingCount == 2)
        #expect(line.failed.map(\.id) == ["c"] && line.failedCount == 1 && line.failedTargets == [album])
        line = await downloads.line(most: 1)
        #expect(line.waiting.map(\.id) == ["b"] && line.waitingCount == 2)
        core.answers.holdsDownloads = false
    }

    /// A song in two downloads is one song. A song that failed is not on its way.
    @Test func countsTheSongsOnTheirWay() async throws {
        let playlist = FfiPinTarget.playlist(id: "p")
        core.answers.songs = ["a", "b", "c", "d"].map { .fake($0) }
        core.answers.members = [album: ["a", "b", "c"], playlist: ["b", "d"]]
        core.answers.pins = [playlist, album]
        core.answers.paused = ["c"]
        core.answers.holdsDownloads = true
        await downloads.refresh()
        try await eventually { loading.count == 1 && downloads.remaining == 3 }
        core.answers.holdsDownloads = false
        try await eventually { loading.isEmpty && downloads.remaining == 0 }
    }

    @Test func countsNothingOfAClosedLibrary() async throws {
        core.answers.holdsDownloads = true
        try await downloads.download(album)
        try await eventually { downloads.remaining == 2 }
        downloads.stop()
        #expect(downloads.remaining == 0)
        core.answers.holdsDownloads = false
    }

    @Test func knowsTheSizeOfWhatLoads() async throws {
        core.answers.songs = [.fake("a", suffix: "flac", isLossless: true), .fake("b", suffix: "opus")]
        core.answers.songs[0].sizeBytes = 30_000_000
        core.answers.songs[1].sizeBytes = 2_000_000
        core.answers.songs[1].durationSecs = 100
        core.answers.holdsDownloads = true
        connection.settings.concurrentDownloads = 2
        try await downloads.download(album)
        try await eventually { loading == ["a", "b"] }
        // The second one becomes an MP3 with 320 kbps on its way.
        #expect(downloads.loading.map(\.size) == [30_000_000, 4_000_000])
        #expect(downloads.loading.map(\.isConverted) == [false, true])
        core.answers.holdsDownloads = false
    }

    @Test func tellsHowFarASongIs() {
        let song = LoadingSong(song: .fake("a"), target: album, size: 8_000_000, isConverted: false)
        #expect(loadingText(song, arrived: nil) == "Starting" && loadingPart(song, arrived: nil) == 0)
        #expect(loadingText(song, arrived: 2_000_000) == "2 MB of 8 MB" && loadingPart(song, arrived: 2_000_000) == 0.25)
        let converted = LoadingSong(song: .fake("a"), target: album, size: 8_000_000, isConverted: true)
        #expect(loadingText(converted, arrived: 2_000_000) == "2 MB of about 8 MB")
        // The guess was too low.
        #expect(loadingText(converted, arrived: 9_000_000) == "9 MB" && loadingPart(converted, arrived: 9_000_000) == 1)
        let unknown = LoadingSong(song: .fake("a"), target: album, size: nil, isConverted: false)
        #expect(loadingText(unknown, arrived: 2_000_000) == "2 MB" && loadingPart(unknown, arrived: 2_000_000) == nil)
    }

    @Test func tellsWhichSongsWereSaved() async throws {
        core.answers.downloadErrors = ["a": [.Http(detail: "")]]
        var saved: [String] = []
        downloads.onSaved = { saved.append($0.id) }
        try await downloads.download(album)
        try await eventually { downloads.collections[album] == .incomplete(missing: 1) }
        #expect(saved == ["b"])
    }

    @Test func asksForMP3WhenIOSDoesNotPlayTheFile() async throws {
        core.answers.songs = [.fake("a", suffix: "opus"), .fake("b", suffix: "flac", isLossless: true)]
        connection.update(isOnline: true, isLimited: true)
        downloads.usesMobileData = true
        try await downloads.download(album)
        try await eventually { downloads.collections[album] == .complete }
        #expect(asked == ["download a mp3320 false", "download b original false"])
    }

    @Test func continuesAfterARestart() async throws {
        core.answers.pins = [album]
        core.answers.files = ["a"]
        await downloads.refresh()
        #expect(downloads.songIDs == ["a"])
        try await eventually { downloads.collections[album] == .complete }
        #expect(asked == ["download b original false"])
    }

    @Test func loadsOnlyWhatIsDue() async throws {
        core.answers.pins = [album]
        core.answers.paused = ["a"]
        await downloads.refresh()
        try await eventually { downloads.collections[album] == .incomplete(missing: 1) }
        #expect(asked == ["download b original false"])
    }

    @Test func aSongThatWaitsIsNotAskedForAgainAndAgain() async throws {
        core.answers.pins = [album]
        core.answers.paused = ["a", "b"]
        await downloads.refresh()
        await downloads.refresh()
        try await eventually { downloads.collections[album] == .incomplete(missing: 2) }
        try await aMoment()
        #expect(asked.isEmpty)
    }

    @Test func triesAgainWhenTheCoreSaysSo() async throws {
        core.answers.pins = [album]
        core.answers.paused = ["a", "b"]
        core.answers.retryAt = Int64(Date.now.timeIntervalSince1970)
        await downloads.refresh()
        try await eventually { downloads.collections[album] == .incomplete(missing: 2) }
        core.answers.paused = []
        core.answers.retryAt = nil
        try await eventually { downloads.collections[album] == .complete }
    }

    @Test func waitsForWiFi() async throws {
        connection.update(isOnline: true, isLimited: true)
        try await downloads.download(album)
        try await eventually { downloads.pause == .needsWiFi && downloads.collections[album] == .waiting(missing: 2) }
        #expect(asked.isEmpty)
        downloads.usesMobileData = true
        try await eventually { downloads.collections[album] == .complete }
        #expect(downloads.pause == nil)
    }

    @Test func continuesWhenTheConnectionComesBack() async throws {
        connection.update(isOnline: false, isLimited: false)
        try await downloads.download(album)
        try await eventually { downloads.pause == .offline }
        #expect(asked.isEmpty)
        connection.update(isOnline: true, isLimited: false)
        try await eventually { downloads.collections[album] == .complete }
    }

    /// The app started, and no sync worked so far.
    @Test func saysSoWhenTheServerWasNeverReached() async throws {
        core.answers.bootstrap = .failure(.Http(detail: ""))
        let server = try #require(URL(string: "https://example.com"))
        try await session.finish(
            SignedIn(account: Account(server: server, userID: "u1", username: "alice"), token: "new"))
        #expect(!session.isConnected)
        try await downloads.download(album)
        try await eventually { downloads.pause == .offline }
        #expect(asked.isEmpty)
    }

    @Test func aServerThatIsAwayStopsTheRound() async throws {
        core.answers.downloadErrors = ["a": [.Offline(detail: "")]]
        try await downloads.download(album)
        try await eventually { downloads.pause == .offline }
        try await aMoment()
        #expect(asked == ["download a original false"] && downloads.collections[album] == .waiting(missing: 2))
        await downloads.refresh()
        try await eventually { downloads.collections[album] == .complete }
    }

    @Test func stopsWhenThePhoneIsFull() async throws {
        space = 900_000_000
        try await downloads.download(album)
        try await eventually { downloads.pause == .phoneFull }
        #expect(asked.isEmpty)
    }

    // MARK: The limit

    @Test func changesTheLimit() async throws {
        try await downloads.setLimit(8)
        #expect(core.answers.maxBytes == 8_000_000_000 && connection.settings.musicLimit == 8)
        try await downloads.setLimit(nil)
        #expect(core.answers.maxBytes == UInt64(Int64.max) && connection.settings.musicLimit == nil)
    }

    /// The core keeps the old limit then, and the setting has to say so.
    @Test func aLimitBelowTheKeptMusicChangesNothing() async throws {
        try await downloads.setLimit(8)
        core.answers.limitError = .AudioStorageFull
        await #expect(throws: FfiError.self) { try await downloads.setLimit(1) }
        #expect(core.answers.maxBytes == 8_000_000_000 && connection.settings.musicLimit == 8)
    }

    @Test func aHigherLimitContinuesTheDownloads() async throws {
        try await downloads.setLimit(1)
        core.answers.downloadErrors = ["a": [.AudioStorageFull]]
        try await downloads.download(album)
        try await eventually { downloads.pause == .limitReached }
        #expect(asked == ["download a original false"])
        // A sync in the meantime neither hides that nor asks the server again.
        await downloads.refresh(afterSync: true)
        try await aMoment()
        #expect(downloads.pause == .limitReached && asked.count == 1)
        try await downloads.setLimit(2)
        try await eventually { downloads.collections[album] == .complete }
        #expect(downloads.pause == nil)
    }

    /// Away from Wi-Fi, favorites do not begin. So nothing else would find out that there is room again.
    @Test(arguments: [true, false]) func roomIsNoticedAwayFromWiFi(raisesLimit: Bool) async throws {
        let other = FfiPinTarget.album(id: "y")
        core.answers.members[other] = ["c"]
        try await downloads.setLimit(1)
        try await downloads.download(other)
        try await eventually { downloads.collections[other] == .complete }
        core.answers.downloadErrors = ["a": [.AudioStorageFull]]
        core.answers.members[.starred] = ["a"]
        try await downloads.setKeeps(.starred, true)
        try await eventually { downloads.pause == .limitReached }
        connection.update(isOnline: true, isLimited: true)
        try await aMoment()
        #expect(downloads.pause == .limitReached)
        if raisesLimit { try await downloads.setLimit(nil) } else { try await downloads.remove(other) }
        try await aMoment()
        #expect(downloads.pause == nil)
    }

    @Test func aLowerLimitMakesNoRoom() async throws {
        try await downloads.setLimit(4)
        core.answers.downloadErrors = ["a": [.AudioStorageFull]]
        try await downloads.download(album)
        try await eventually { downloads.pause == .limitReached }
        try await downloads.setLimit(2)
        try await aMoment()
        #expect(downloads.pause == .limitReached)
    }

    @Test func aRemovedDownloadMakesRoomForTheNext() async throws {
        let other = FfiPinTarget.album(id: "y")
        core.answers.members[other] = ["c"]
        try await downloads.download(other)
        try await eventually { downloads.collections[other] == .complete }
        core.answers.downloadErrors = ["a": [.AudioStorageFull]]
        try await downloads.download(album)
        try await eventually { downloads.pause == .limitReached }
        try await downloads.remove(other)
        try await eventually { downloads.collections[album] == .complete && downloads.pause == nil }
    }

    @Test func nothingWaitsForRoomWhenNothingIsMissing() async throws {
        core.answers.downloadErrors = ["a": [.AudioStorageFull]]
        try await downloads.download(album)
        try await eventually { downloads.pause == .limitReached }
        core.answers.files = ["a", "b"]
        await downloads.refresh()
        try await eventually { downloads.pause == nil }
    }

    @Test func stillSaysThatTheLimitIsReachedAfterARestart() async throws {
        core.answers.downloadErrors = ["a": [.AudioStorageFull]]
        try await downloads.download(album)
        try await eventually { downloads.pause == .limitReached }
        let next = DownloadService(
            session: session, connection: connection, library: LibraryStore { [session] in session.core }, defaults: defaults,
            freeSpace: { 50_000_000_000 })
        await next.refresh()
        for _ in 0..<300 where next.pause == nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(next.pause == .limitReached && asked.count == 1)
    }

    @Test func tellsHowMuchRoomThePhoneHas() {
        #expect(downloads.available == 50_000_000_000)
        space = .max  // iOS did not say.
        #expect(downloads.available == nil)
        space = -1
        #expect(downloads.available == 0)
    }

    @Test func tellsWhatIsUsedAndWhatIsLeft() {
        #expect(storageText(used: 25_600_000, available: 38_200_000_000) == "25.6 MB used. 38.2 GB Available")
        #expect(storageText(used: 0, available: 0) == "0 MB used. 0 MB Available")
        #expect(storageText(used: 3_000_000_000, available: nil) == "3 GB used")
    }

    @Test func tellsHowManySongsUseIt() {
        #expect(roomText(used: 25_600_000, songs: 1, available: 38_200_000_000) == "25.6 MB used · 1 track · 38.2 GB available")
        #expect(roomText(used: 0, songs: 0, available: 0) == "0 MB used · 0 tracks · 0 MB available")
        #expect(roomText(used: 3_000_000_000, songs: 79, available: nil) == "3 GB used · 79 tracks")
        let french = Locale(identifier: "fr")
        #expect(sizeText(0, locale: french).hasSuffix("Mo") && sizeText(8_000_000_000, locale: french).hasSuffix("Go"))
    }

    @Test func aSongThatFailsDoesNotStopTheOthers() async throws {
        core.answers.downloadErrors = ["a": [.Http(detail: "")]]
        try await downloads.download(album)
        try await eventually { downloads.collections[album] == .incomplete(missing: 1) }
        #expect(downloads.songIDs == ["b"])
        // Asking again is a new try.
        try await downloads.download(album)
        try await eventually { downloads.collections[album] == .complete }
    }

    /// iOS stops the app in the background, and the song it was loading breaks off.
    @Test func aSongThatBrokeOffInTheBackgroundIsTriedAgainAtOnce() async throws {
        core.answers.holdsDownloads = true
        core.answers.downloadErrors = ["a": [.Http(detail: "")]]
        try await downloads.download(album)
        try await eventually { !asked.isEmpty }
        downloads.screenChanged(isOnScreen: false)
        core.answers.holdsDownloads = false
        try await eventually { downloads.collections[album] == .complete }
    }

    @Test func removingDeletesTheFiles() async throws {
        try await downloads.download(album)
        try await eventually { downloads.collections[album] == .complete }
        try await downloads.remove(album)
        #expect(core.journal.all.suffix(2) == ["unpin album:x", "clear unpinned"])
        #expect(downloads.collections.isEmpty && downloads.songIDs.isEmpty && core.answers.files.isEmpty)
    }

    @Test func removingDuringADownloadCleansUpAfterIt() async throws {
        core.answers.holdsDownloads = true
        try await downloads.download(album)
        try await eventually { !asked.isEmpty }
        try await downloads.remove(album)
        core.answers.holdsDownloads = false
        try await eventually { core.journal.all.last == "clear unpinned" && asked.count == 1 && core.journal.all.count { $0 == "clear unpinned" } == 2 }
        try await aMoment()
        #expect(asked == ["download a original false"] && core.answers.files.isEmpty)
        #expect(downloads.songIDs.isEmpty && downloads.collections.isEmpty)
    }

    @Test func aSongOfAnotherDownloadStays() async throws {
        let playlist = FfiPinTarget.playlist(id: "p")
        core.answers.members[playlist] = ["b", "c"]
        try await downloads.download(album)
        try await downloads.download(playlist)
        try await eventually { downloads.collections == [album: .complete, playlist: .complete] }
        try await downloads.remove(album)
        #expect(downloads.songIDs == ["b", "c"])
    }

    @Test func stopsForAnotherAccount() async throws {
        core.answers.holdsDownloads = true
        try await downloads.download(album)
        try await eventually { !asked.isEmpty }
        try await session.signOut()
        core.answers.holdsDownloads = false
        try await aMoment()
        #expect(asked == ["download a original false"])
        #expect(downloads.collections.isEmpty && downloads.songIDs.isEmpty && downloads.stats == nil)
    }

    @Test func anEndedSessionShowsDownloadsButLoadsNothing() async throws {
        core.answers.pins = [album]
        core.answers.files = ["a"]
        session.sessionEnded()
        await downloads.refresh()
        try await eventually { downloads.collections[album] == .waiting(missing: 1) }
        #expect(downloads.songIDs == ["a"] && asked.isEmpty)
    }

    // MARK: Favorites

    private func keepFavorites(_ ids: [String]) async throws {
        core.answers.members[.starred] = ids
        try await downloads.setKeeps(.starred, true)
        try await eventually { downloads.collections[.starred] == .complete }
    }

    @Test func favoritesFollowTheHearts() async throws {
        #expect(!downloads.keeps(.starred))
        try await keepFavorites(["a"])
        #expect(downloads.keeps(.starred) && downloads.songIDs == ["a"])
        core.answers.members[.starred] = ["b", "a"]
        await downloads.refresh()
        try await eventually { downloads.songIDs == ["a", "b"] }
    }

    @Test func favoritesComeLast() async throws {
        core.answers.members[.starred] = ["c"]
        connection.update(isOnline: false, isLimited: false)
        try await downloads.setKeeps(.starred, true)
        try await downloads.download(album)
        connection.update(isOnline: true, isLimited: false)
        try await eventually { downloads.collections == [album: .complete, .starred: .complete] }
        #expect(asked == ["a", "b", "c"].map { "download \($0) original false" })
    }

    @Test func favoritesNeverUseMobileData() async throws {
        core.answers.members[.starred] = ["c"]
        connection.update(isOnline: true, isLimited: true)
        downloads.usesMobileData = true
        try await downloads.setKeeps(.starred, true)
        try await downloads.download(album)
        try await eventually { downloads.collections[album] == .complete }
        try await aMoment()
        #expect(downloads.collections[.starred] == .waiting(missing: 1) && downloads.pause == nil)
        #expect(downloads.songIDs == ["a", "b"])
        connection.update(isOnline: true, isLimited: false)
        try await eventually { downloads.collections[.starred] == .complete }
    }

    @Test func aRemovedHeartFreesTheFile() async throws {
        try await keepFavorites(["a", "b"])
        await downloads.refresh(afterSync: true)
        #expect(!core.journal.all.contains("clear unpinned"))
        core.answers.members[.starred] = ["a"]
        // The server may still refuse the change.
        await downloads.refresh()
        #expect(downloads.songIDs == ["a", "b"])
        await downloads.refresh(afterSync: true)
        #expect(downloads.songIDs == ["a"] && core.journal.all.suffix(2) == ["pin starred", "clear unpinned"])
        await downloads.refresh(afterSync: true)
        #expect(core.journal.all.count { $0 == "clear unpinned" } == 1)
    }

    @Test func turningItOffDeletesOnlyWhatNothingElseNeeds() async throws {
        try await downloads.download(album)
        try await keepFavorites(["b", "c"])
        try await eventually { downloads.songIDs == ["a", "b", "c"] }
        try await downloads.setKeeps(.starred, false)
        #expect(!downloads.keeps(.starred) && downloads.songIDs == ["a", "b"])
    }

    // MARK: Mixes

    private func put(_ songs: [String], in target: FfiPinTarget, slug: String, kind: String) {
        core.answers.members[target] = songs
        core.answers.members[.playlist(id: slug)] = songs
        core.answers.playlists.removeAll { $0.id == slug }
        core.answers.playlists.append(.mix(slug, kind: kind, songs: Int64(songs.count)))
    }

    private func keepWeeklyRadar(_ songs: [String]) async throws {
        put(songs, in: .weeklyRadar, slug: "balanced", kind: "discovery")
        try await downloads.setKeeps(.weeklyRadar, true)
        try await eventually { downloads.collections[.weeklyRadar] == .complete }
    }

    @Test func mixesComeAfterTheFavorites() async throws {
        core.answers.members[.starred] = ["c"]
        core.answers.members[.driveMix] = ["d"]
        core.answers.songs.append(.fake("d"))
        connection.update(isOnline: false, isLimited: false)
        try await downloads.setKeeps(.driveMix, true)
        try await downloads.setKeeps(.starred, true)
        try await downloads.download(album)
        connection.update(isOnline: true, isLimited: false)
        try await eventually { downloads.collections == [album: .complete, .starred: .complete, .driveMix: .complete] }
        #expect(asked == ["a", "b", "c", "d"].map { "download \($0) original false" })
    }

    @Test func mixesNeverUseMobileData() async throws {
        connection.update(isOnline: true, isLimited: true)
        downloads.usesMobileData = true
        put(["a"], in: .weeklyRadar, slug: "balanced", kind: "discovery")
        try await downloads.setKeeps(.weeklyRadar, true)
        try await aMoment()
        #expect(asked.isEmpty && downloads.collections[.weeklyRadar] == .waiting(missing: 1))
        connection.update(isOnline: true, isLimited: false)
        try await eventually { downloads.collections[.weeklyRadar] == .complete }
    }

    /// Away from Wi-Fi, last week's songs are better than none.
    @Test func lastWeeksSongsStayUntilTheNewOnesAreHere() async throws {
        try await keepWeeklyRadar(["a", "b"])
        connection.update(isOnline: true, isLimited: true)
        put(["b", "c"], in: .weeklyRadar, slug: "balanced", kind: "discovery")
        await downloads.refresh(afterSync: true)
        try await aMoment()
        #expect(downloads.songIDs == ["a", "b"])
        connection.update(isOnline: true, isLimited: false)
        try await eventually { downloads.songIDs == ["a", "b", "c"] }
        await downloads.refresh(afterSync: true)
        #expect(downloads.songIDs == ["b", "c"] && core.journal.all.suffix(2) == ["pin weeklyRadar", "clear unpinned"])
        await downloads.refresh(afterSync: true)
        #expect(core.journal.all.count { $0 == "clear unpinned" } == 1)
    }

    /// Otherwise the songs of every week the app was closed would stay for good.
    @Test func aMixThatChangedWhileTheAppWasClosedIsCleanedUp() async throws {
        try await keepWeeklyRadar(["a"])
        put(["b"], in: .weeklyRadar, slug: "balanced", kind: "discovery")
        core.answers.files.insert("b")
        let next = DownloadService(
            session: session, connection: connection, library: LibraryStore { [session] in session.core }, defaults: defaults,
            freeSpace: { 50_000_000_000 })
        await next.refresh(afterSync: true)
        #expect(next.songIDs == ["b"])
    }

    /// The server writes its mixes anew, and a sync can come in between.
    @Test func anEmptyMixDeletesNothing() async throws {
        try await keepWeeklyRadar(["a"])
        put([], in: .weeklyRadar, slug: "balanced", kind: "discovery")
        await downloads.refresh(afterSync: true)
        #expect(downloads.songIDs == ["a"] && !core.journal.all.contains("clear unpinned"))
    }

    /// The new songs could never come if the old ones took their room.
    @Test func lastWeeksSongsMakeRoomWhenTheLimitIsReached() async throws {
        try await keepWeeklyRadar(["a"])
        core.answers.downloadErrors = ["b": [.AudioStorageFull]]
        put(["b"], in: .weeklyRadar, slug: "balanced", kind: "discovery")
        await downloads.refresh(afterSync: true)
        try await eventually { downloads.pause == .limitReached }
        await downloads.refresh(afterSync: true)
        try await eventually { downloads.songIDs == ["b"] && downloads.pause == nil }
    }

    /// Without one from the server, the core makes another Drive Mix each day.
    @Test func aDriveMixOfThePhoneChangesWithTheDay() async throws {
        core.answers.members[.driveMix] = ["a"]
        try await downloads.setKeeps(.driveMix, true)
        try await eventually { downloads.collections[.driveMix] == .complete }
        core.answers.members[.driveMix] = ["b"]
        await downloads.refresh(afterSync: true)
        try await eventually { downloads.songIDs == ["a", "b"] }
        await downloads.refresh(afterSync: true)
        #expect(downloads.songIDs == ["a", "b"])
        today += 86_400
        await downloads.refresh(afterSync: true)
        #expect(downloads.songIDs == ["b"])
    }

    @Test func seasonalMixesFollowTheSeasons() async throws {
        let (autumn, winter) = (FfiPinTarget.seasonalPack(slug: "autumn"), FfiPinTarget.seasonalPack(slug: "winter"))
        // Between two seasons there is nothing to load, and the switch stays on.
        try await downloads.setKeeps(.seasonalMixes, true)
        #expect(downloads.keeps(.seasonalMixes) && asked.isEmpty)
        put(["a"], in: autumn, slug: "autumn", kind: "seasonal")
        await downloads.refresh(afterSync: true)
        try await eventually { downloads.collections[autumn] == .complete }
        core.answers.playlists = []
        put(["b"], in: winter, slug: "winter", kind: "seasonal")
        await downloads.refresh(afterSync: true)
        try await eventually { downloads.collections[winter] == .complete }
        #expect(downloads.songIDs == ["b"] && downloads.collections[autumn] == nil)
        try await downloads.setKeeps(.seasonalMixes, false)
        #expect(downloads.collections.isEmpty && downloads.songIDs.isEmpty && !downloads.keeps(.seasonalMixes))
    }

    /// A sync looks at the mixes one after the other, and the switch can go off in the middle of it.
    @Test func aMixTurnedOffDuringASyncStaysOff() async throws {
        try await keepWeeklyRadar(["a"])
        put(["b"], in: .weeklyRadar, slug: "balanced", kind: "discovery")
        core.answers.files.insert("b")
        let pins = { [core] in core.journal.all.count { $0 == "pin weeklyRadar" } }
        // As long as it reads, the sync has not reached the mixes.
        for wait in stride(from: 0, to: 400, by: 2) {
            core.answers.pins = [.weeklyRadar]
            await downloads.refresh()
            defaults.removeObject(forKey: "mixContents")
            let before = pins()
            let sync = Task { await downloads.refresh(afterSync: true) }
            for _ in 0..<wait { await Task.yield() }
            let isPinned = pins() > before
            try await downloads.setKeeps(.weeklyRadar, false)
            await sync.value
            #expect(!core.answers.pins.contains(.weeklyRadar), "after \(wait)")
            if isPinned { break }
        }
    }

    @Test func aSeasonTurnedOffDuringASyncStaysOff() async throws {
        let autumn = FfiPinTarget.seasonalPack(slug: "autumn")
        for wait in stride(from: 0, to: 200, by: 2) {
            core.answers.playlists = []
            try await downloads.setKeeps(.seasonalMixes, true)
            put(["a"], in: autumn, slug: "autumn", kind: "seasonal")
            let before = core.journal.all.count { $0.hasPrefix("pin seasonalPack") }
            let sync = Task { await downloads.refresh(afterSync: true) }
            for _ in 0..<wait { await Task.yield() }
            let isPinned = core.journal.all.count { $0.hasPrefix("pin seasonalPack") } > before
            try await downloads.setKeeps(.seasonalMixes, false)
            await sync.value
            #expect(core.answers.pins.isEmpty, "after \(wait)")
            if isPinned { break }
        }
    }

    @Test func tellsWhichSwitchWasNotSaved() async {
        core.answers.pinError = .Database(detail: "")
        await downloads.choose(.driveMix, true)
        #expect(downloads.notSaved == .driveMix && !downloads.keeps(.driveMix))
        core.answers.pinError = nil
        await downloads.choose(.starred, true)
        #expect(downloads.notSaved == nil && downloads.keeps(.starred))
    }

    @Test func aSeasonThatIsAlreadyHereStartsAtOnce() async throws {
        put(["a"], in: .seasonalPack(slug: "autumn"), slug: "autumn", kind: "seasonal")
        try await downloads.setKeeps(.seasonalMixes, true)
        try await eventually { downloads.songIDs == ["a"] }
    }
}
