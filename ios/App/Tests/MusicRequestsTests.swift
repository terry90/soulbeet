import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
final class FakeCatalogServer: CatalogAsking {
    var asked: [SongRequest] = []
    var answers: [Result<SongAnswer, any Error>] = []
    var holds = false
    var folder: Result<Bool, any Error> = .success(true)

    func ask(for song: SongRequest) async throws -> SongAnswer {
        asked.append(song)
        let number = asked.count
        while holds { try? await Task.sleep(for: .milliseconds(5)) }
        guard !answers.isEmpty else { return .started(request: "r\(number)", batch: "b\(number)", job: "j\(number)") }
        return try answers.removeFirst().get()
    }

    func hasFolder() async throws -> Bool { try folder.get() }
    var editionsAsked: [String?] = []
    func editions(group: String?, artist: String, title: String) async throws -> [Edition] {
        editionsAsked.append(group)
        return [
            Edition(id: "e1", title: title + " (Deluxe)", year: "2022", country: "GB", disambiguation: nil, format: "CD", trackCount: 18)
        ]
    }
}

extension FfiOnItsWay {
    static func fake(
        requests: [String: FfiStanding] = [:], songs: [String: FfiStanding] = [:], albums: [String: FfiStanding] = [:]
    ) -> FfiOnItsWay { FfiOnItsWay(requests: requests, songs: songs, albums: albums) }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct MusicRequestsTests {
    private let core = FakeCore()
    private let connection = Connection()
    private let server = FakeCatalogServer()
    private let requests: MusicRequests
    private let world = World()

    /// What the rest of the app would do.
    @MainActor private final class World {
        var played: [String] = []
        var said: [String] = []
        var offered: [String] = []
        var openedTransfers = 0
        var syncs = 0
        var choices = 0
        var owned = OwnedMusic()
        /// What the next sync brings.
        var afterSync: OwnedMusic?
    }

    private let tide = FfiOnlineTrackMatch.fake("Tide")
    private let morning = FfiOnlineAlbumMatch.fake("Morning")

    init() async {
        let (core, world) = (core, world)
        requests = MusicRequests(
            server: server, connection: connection, owned: { world.owned }, choices: { world.choices },
            patience: .milliseconds(150), longest: .milliseconds(400)
        ) { core }
        requests.play = { world.played.append($0.id) }
        requests.tell = { world.said.append($0) }
        requests.offerSources = { target, found in
            switch target {
            case .song(let title, _, _, _, _, _, _, _): world.offered.append("\(title) \(found?.searchId ?? "nil")")
            case .album(_, let title, _): world.offered.append("\(title) \(found?.searchId ?? "nil")")
            case .words: break
            }
        }
        requests.openTransfers = { world.openedTransfers += 1 }
        requests.sync = {
            world.syncs += 1
            if let after = world.afterSync { world.owned = after }
        }
        await requests.checkFolder()
        requests.received(Self.list())
    }

    private static func list(
        _ onItsWay: FfiOnItsWay = .fake(), _ freshness: FfiFreshness = .live, lists: UInt32 = 1, holds: Bool = false,
        waiting: [FfiWaiting] = []
    ) -> FfiTransferSnapshot {
        var list = FfiTransferSnapshot.fake()
        list.items = []
        list.groups = waiting.map { waiting in
            var group = FfiTransferGroup.fake(waiting.jobId, .needsSource)
            group.waiting = waiting
            return group
        }
        list.onItsWay = onItsWay
        list.freshness = freshness
        list.lists = lists
        list.holdsRequests = holds
        return list
    }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(core.journal.all) \(world.said) \(requests.slot(of: tide))", sourceLocation: line)
    }

    private func news(_ stage: FfiAcquireAndPlayStage, request: String = "r1", title: String = "Tide") {
        requests.received(
            FfiAcquireAndPlayEvent(requestId: request, artist: "Artist", title: title, recordingMbid: nil, stage: stage))
    }

    private func ready(_ id: String? = "s1", owned: Bool = false) -> FfiAcquireAndPlayStage {
        .ready(navidromeSongId: id, codec: "flac", isLossy: false, alreadyOwned: owned, backendId: nil)
    }

    private func started() async throws {
        requests.press(tide)
        try await eventually { core.journal.all.contains("follow r1 j1") }
    }

    // MARK: Asking once

    @Test func twoTapsAskOnce() async throws {
        server.holds = true
        requests.press(tide)
        requests.press(tide)
        requests.get(tide, plays: false)
        // Its row on another page, from another catalog.
        requests.press(.fake("Tide", id: "musicbrainz:1"))
        #expect(requests.slot(of: tide) == .getting(percent: nil, isOld: false))
        server.holds = false
        try await eventually { core.journal.all.contains("follow r1 j1") }
        requests.press(tide)
        #expect(server.asked.count == 1 && server.asked.first?.plays == true && server.asked.first?.album == "Album")
    }

    @Test func twoTapsAskOnceForAnAlbum() async throws {
        core.answers.holdsAlbums = true
        requests.get(morning)
        requests.get(morning)
        #expect(requests.slot(of: morning) == .getting(percent: nil, isOld: false))
        try await eventually { !core.journal.all.isEmpty }
        core.answers.holdsAlbums = false
        try await eventually { world.said.count == 1 }
        requests.get(morning)
        #expect(core.journal.all.filter { $0.hasPrefix("get album") }.count == 1)
        #expect(world.said == ["Queued “Morning” for download."])
    }

    @Test func asksNothingWithoutAFolder() async throws {
        server.folder = .success(false)
        await requests.checkFolder()
        #expect(requests.folder == .missing)
        requests.press(tide)
        requests.get(morning)
        try await Task.sleep(for: .milliseconds(50))
        #expect(server.asked.isEmpty && core.journal.all.isEmpty && requests.slot(of: tide) == .get)
        #expect(world.said.last == "Choose a music folder on the Soulbeet website before downloading.")
    }

    /// The server checks it again, so a lost answer must not stand in the way.
    @Test func anUnknownFolderStopsNothing() async throws {
        server.folder = .failure(SignInError.server(500))
        await requests.checkFolder()
        // It was there a moment ago.
        #expect(requests.folder == .ready)
        requests.close()
        await requests.checkFolder()
        #expect(requests.folder == .unknown)
        requests.received(Self.list())
        requests.press(tide)
        try await eventually { server.asked.count == 1 }
    }

    @Test func asksNothingWhileTheListIsOld() async throws {
        requests.received(Self.list(holds: true))
        requests.press(tide)
        requests.get(morning)
        requests.close()
        requests.press(tide)
        try await Task.sleep(for: .milliseconds(50))
        #expect(server.asked.isEmpty && core.journal.all.isEmpty)
        #expect(
            world.said == [
                "No connection to the server. You can download when it is back.",
                "No connection to the server. You can download when it is back.",
                "Still connecting to your library. Try again in a moment.",
            ])
    }

    @Test func offlineOnlyAsksNothing() async throws {
        connection.settings.isOfflineOnly = true
        requests.press(tide)
        requests.get(morning)
        try await Task.sleep(for: .milliseconds(50))
        #expect(server.asked.isEmpty && core.journal.all.isEmpty)
    }

    // MARK: What the list says

    @Test func showsProgressFromTheList() async throws {
        try await started()
        requests.received(Self.list(.fake(requests: ["j1": .getting(percent: 40)])))
        #expect(requests.slot(of: tide) == .getting(percent: 40, isOld: false))
    }

    @Test func showsWhatWasStartedElsewhere() async throws {
        let key = try #require(tide.nameKey)
        requests.received(Self.list(.fake(songs: [key: .getting(percent: 7)])))
        #expect(requests.slot(of: tide) == .getting(percent: 7, isOld: false))
        requests.press(tide)
        #expect(requests.slot(of: FfiOnlineTrackMatch.fake("Tide (Live)")) == .get && server.asked.isEmpty)
    }

    @Test func keepsTheRowWhileTheConnectionIsGone() async throws {
        try await started()
        requests.received(Self.list(.fake(requests: ["j1": .getting(percent: 40)])))
        requests.received(Self.list(.fake(requests: ["j1": .getting(percent: 40)]), .stale, holds: true))
        #expect(requests.slot(of: tide) == .getting(percent: 40, isOld: true))
        requests.press(tide)
        // Longer than the time after which a request without files is let go.
        try await Task.sleep(for: .milliseconds(600))
        #expect(requests.slot(of: tide) == .getting(percent: 40, isOld: true) && server.asked.count == 1)
        requests.received(Self.list(.fake(requests: ["j1": .getting(percent: 90)]), lists: 2))
        #expect(requests.slot(of: tide) == .getting(percent: 90, isOld: false))
    }

    @Test func aSongThatNeedsAMatchLeadsToTransfers() async throws {
        core.answers.listed = ["Tide": .needsMatch]
        requests.watch([tide])
        try await eventually { requests.slot(of: tide) == .inTransfers(needsAttention: true) }
        requests.press(tide)
        #expect(world.openedTransfers == 1 && server.asked.isEmpty)
    }

    @Test func aStoppedSongCanBeAskedForAgain() async throws {
        try await started()
        requests.received(Self.list(.fake(requests: ["j1": .free])))
        #expect(requests.slot(of: tide) == .get)
        // No late word brings it back.
        news(.importing)
        #expect(requests.slot(of: tide) == .get)
    }

    @Test func aMissedEndIsLookedUp() async throws {
        requests.queued(
            .song(title: "Tide", artist: "Artist", album: nil, recordingMbid: nil, seconds: nil, key: nil, disc: nil, position: nil),
            FfiPickQueued(queued: 1, alreadyRunning: 0, album: nil, services: ["Soulseek"], transfers: ["t1"]))
        #expect(requests.slot(of: tide) == .getting(percent: nil, isOld: false))
        world.afterSync = OwnedMusic(songs: [song("Tide")], albums: [])
        try await eventually { requests.slot(of: tide) == .ready }
        #expect(world.syncs == 1 && world.played.isEmpty)
    }

    // MARK: Playing

    @Test func playsWhenItArrives() async throws {
        core.answers.songsOnServer = [.fake("s1")]
        try await started()
        news(.importing)
        #expect(requests.slot(of: tide) == .getting(percent: nil, isOld: false))
        news(ready())
        try await eventually { world.played == ["s1"] }
        #expect(requests.slot(of: tide) == .ready)
        // The core may tell the end twice.
        news(ready())
        try await Task.sleep(for: .milliseconds(50))
        #expect(world.played == ["s1"])
    }

    @Test func doesNotPlayAfterOtherMusicWasChosen() async throws {
        core.answers.songsOnServer = [.fake("s1")]
        try await started()
        world.choices += 1
        news(ready())
        try await eventually { requests.slot(of: tide) == .ready }
        #expect(world.played.isEmpty && world.said == ["“Tide” is in your library now."])
    }

    @Test func downloadOnlyNeverPlays() async throws {
        core.answers.songsOnServer = [.fake("s1")]
        requests.get(tide, plays: false)
        try await eventually { core.journal.all.contains("follow r1 j1") }
        news(ready())
        try await eventually { requests.slot(of: tide) == .ready }
        #expect(world.played.isEmpty && server.asked.first?.plays == false)
        #expect(world.said == ["Queued “Tide” for download.", "“Tide” is in your library now."])
    }

    @Test func aSongOfTheLibraryPlaysAtOnce() async throws {
        world.owned = OwnedMusic(songs: [song("Tide", id: "mine")], albums: [])
        requests.press(tide)
        #expect(requests.slot(of: tide) == .ready && world.played == ["mine"] && server.asked.isEmpty)
    }

    @Test func theServerMayHaveHadIt() async throws {
        core.answers.songsOnServer = [.fake("s7")]
        server.answers = [.success(.owned(songID: "s7"))]
        requests.press(tide)
        try await eventually { world.played == ["s7"] }
    }

    @Test func aSongWithoutAnIDIsLookedUp() async throws {
        world.afterSync = OwnedMusic(songs: [song("Tide", id: "s3")], albums: [])
        try await started()
        news(ready(nil))
        try await eventually { world.played == ["s3"] }
        #expect(world.syncs == 1)
    }

    @Test func newsBeforeTheAnswerCounts() async throws {
        core.answers.songsOnServer = [.fake("s1")]
        server.holds = true
        requests.press(tide)
        try await eventually { server.asked.count == 1 }
        news(ready())
        try await eventually { world.played == ["s1"] }
        server.holds = false
        try await Task.sleep(for: .milliseconds(50))
        #expect(requests.slot(of: tide) == .ready)
    }

    @Test func newsOfAnotherDeviceChangeNothing() async throws {
        news(ready(), request: "other")
        try await started()
        news(.failed(code: "", message: "", missesInLibrary: false, problem: .badFile), request: "other")
        #expect(requests.slot(of: tide) == .getting(percent: nil, isOld: false) && world.played.isEmpty)
    }

    // MARK: When it does not work

    private var found: FfiPickFound { FfiPickFound(searchId: "q1", candidates: []) }

    @Test func offersSourcesWhenNoneIsSure() async throws {
        try await started()
        news(.needsManualChoice(searchId: "q1", results: [], bestScore: 0.4, threshold: 0.8))
        #expect(requests.slot(of: tide) == .choose && world.said == ["No sure match for “Tide”. Choose a source."])
        requests.press(tide)
        #expect(world.offered == ["Tide q1"] && server.asked.count == 1)
        // The choice was made, here or on another device.
        requests.queued(
            .song(title: "Tide", artist: "Artist", album: nil, recordingMbid: nil, seconds: nil, key: nil, disc: nil, position: nil),
            FfiPickQueued(queued: 1, alreadyRunning: 0, album: nil, services: [], transfers: ["t1"]))
        #expect(requests.slot(of: tide) == .getting(percent: nil, isOld: false))
    }

    @Test func offersTheSourcesTheListKnows() async throws {
        core.answers.waitingSources["j9"] = found
        let waiting = FfiWaiting(
            jobId: "j9", target: .song(title: "Tide", artist: "Artist", album: nil, recordingMbid: nil, seconds: nil,
                key: nil, disc: nil, position: nil),
            nameKey: tide.nameKey)
        requests.received(Self.list(waiting: [waiting]))
        #expect(requests.slot(of: tide) == .choose)
        requests.press(tide)
        try await eventually { world.offered == ["Tide q1"] }
        requests.received(Self.list())
        #expect(requests.slot(of: tide) == .get)
    }

    @Test func anAlbumWithoutASureSourceOffersThem() async throws {
        requests.get(morning)
        try await eventually { world.said.count == 1 }
        requests.received(
            .fallbackToManual(
                batchId: "batch deezer:Morning", searchId: "q2", results: [], bestScore: 0, threshold: 1, reason: .noConfidentMatch))
        #expect(requests.slot(of: morning) == .choose)
        requests.get(morning)
        #expect(world.offered == ["Morning q2"])
    }

    @Test func albumNewsBeforeTheAnswerCount() async throws {
        core.answers.holdsAlbums = true
        requests.get(morning)
        requests.received(.failed(batchId: "batch deezer:Morning", code: "", message: "secret", problem: .notFound))
        core.answers.holdsAlbums = false
        try await eventually { requests.slot(of: morning) == .failed("No matching files were found.") }
    }

    @Test func saysWhyItFailedAndTriesAgainTheSameWay() async throws {
        requests.get(tide, plays: false)
        try await eventually { core.journal.all.contains("follow r1 j1") }
        news(.failed(code: "", message: "secret", missesInLibrary: false, problem: .notFound))
        #expect(requests.slot(of: tide) == .failed("No source has this song"))
        requests.press(tide)
        try await eventually { server.asked.count == 2 }
        #expect(server.asked.last?.plays == false && !world.said.contains { $0.contains("secret") })
    }

    @Test func aRefusalSaysWhy() async throws {
        server.answers = [.failure(DownloadRefused(code: "folder_required", problem: .downloadFailed))]
        requests.press(tide)
        try await eventually { requests.slot(of: tide) == .failed("Set up a music library folder first.") }
        core.answers.albumErrors = [.DownloadRefused(code: "", problem: .diskFull)]
        requests.get(morning)
        try await eventually { requests.slot(of: morning) == .failed("The server is out of space") }
    }

    @Test func aFailedTransferSaysWhy() async throws {
        try await started()
        requests.received(Self.list(.fake(requests: ["j1": .failed(problem: .badFile)])))
        #expect(requests.slot(of: tide) == .failed("The file did not pass the quality check"))
    }

    @Test func aSongThatDoesNotShowLeadsToTransfers() async throws {
        try await started()
        news(.failed(code: "", message: "", missesInLibrary: true, problem: .notAdded))
        requests.received(Self.list(.fake(requests: ["j1": .notShown])))
        #expect(requests.slot(of: tide) == .inTransfers(needsAttention: true))
    }

    /// It may be on its way, so nothing offers a second download.
    @Test func anUnknownEndLeadsToTransfers() async throws {
        core.answers.songsOnServer = [.fake("s1")]
        try await started()
        news(.unconfirmed)
        #expect(requests.slot(of: tide) == .inTransfers(needsAttention: true))
        // It came after all, but nobody waits any more.
        news(ready())
        try await eventually { requests.slot(of: tide) == .ready }
        #expect(world.played.isEmpty)
    }

    // MARK: Albums

    @Test func anAlbumBecomesReadyOnlyWhenWhole() async throws {
        requests.get(morning)
        try await eventually { world.said.count == 1 }
        requests.received(Self.list(.fake(requests: ["batch deezer:Morning": .getting(percent: 50)])))
        #expect(requests.slot(of: morning) == .getting(percent: 50, isOld: false))
        world.owned = OwnedMusic(songs: [], albums: [album("Morning", songs: 3)])
        #expect(requests.slot(of: morning) == .getting(percent: 50, isOld: false))
        world.afterSync = OwnedMusic(songs: [], albums: [album("Morning", songs: 10)])
        requests.received(Self.list(.fake(requests: ["batch deezer:Morning": .ready])))
        try await eventually { world.syncs == 1 }
        #expect(requests.slot(of: morning) == .ready)
    }

    @Test func aPartOfAnAlbumIsNotReady() {
        world.owned = OwnedMusic(songs: [], albums: [album("Morning", songs: 3)])
        #expect(requests.slot(of: morning) == .get)
    }

    @Test func choosingAnEditionDownloadsThatOne() async throws {
        var morning = morning
        morning.releaseGroupMbid = "g1"
        let edition = try #require(await requests.editions(of: morning).first)
        #expect(server.editionsAsked == ["g1"])
        let album = morning.edition(edition)
        #expect(album.id == "e1" && album.mbid == "e1" && album.title == "Morning (Deluxe)" && album.trackCount == 18)
        #expect(album.provider == "musicbrainz" && album.artist == "Artist" && album.releaseDate == "2022")
        #expect(album.releaseGroupMbid == "g1" && album.format == "CD" && album.country == "GB")
        requests.get(album)
        try await eventually { core.journal.all == ["get album e1"] }
        #expect(requests.slot(of: album) == .getting(percent: nil, isOld: false))
    }

    /// The one of the disc that was pressed, not another song of the same name.
    @Test func asksForTheSongOfThatEdition() async throws {
        var song = tide
        (song.releaseMbid, song.key, song.disc, song.position) = ("r1", "mb:track:r1:t9", 2, 9)
        requests.get(song, plays: false)
        try await eventually { server.asked.count == 1 }
        #expect(server.asked[0].releaseID == "r1" && server.asked[0].catalogKey == "mb:track:r1:t9")
        #expect(server.asked[0].disc == 2 && server.asked[0].position == 9)
    }

    /// Without the sources that were found, for one on the list of transfers.
    @Test func asksAgainForWhatWaits() async throws {
        let waiting = FfiWaiting(
            jobId: "j1", target: .song(title: "Tide", artist: "Harbor", album: nil, recordingMbid: "m1", seconds: 200,
                key: nil, disc: nil, position: nil), nameKey: "k")
        requests.askAgain(waiting)
        try await eventually { server.asked.count == 1 }
        #expect(server.asked[0].title == "Tide" && server.asked[0].recordingID == "m1" && !server.asked[0].plays)
        requests.askAgain(
            FfiWaiting(
                jobId: "j3",
                target: .song(
                    title: "Shore", artist: "Harbor", album: nil, recordingMbid: nil, seconds: nil, key: "mb:track:r:t", disc: 2,
                    position: 7),
                nameKey: "s"))
        try await eventually { server.asked.count == 2 }
        #expect(server.asked[1].catalogKey == "mb:track:r:t" && server.asked[1].disc == 2 && server.asked[1].position == 7)
        requests.askAgain(
            FfiWaiting(jobId: "j2", target: .album(id: "deezer:Morning", title: "Morning", artist: "Artist"), nameKey: nil))
        try await eventually { core.journal.all.contains("get album deezer:Morning") }
    }

    /// The server does not name every one.
    @Test func asksForEachOfTwoWithoutAKey() async throws {
        for title in ["Tide", "Shore"] {
            requests.askAgain(
                FfiWaiting(
                    jobId: title, target: .song(title: title, artist: "Harbor", album: nil, recordingMbid: nil, seconds: nil,
                        key: nil, disc: nil, position: nil),
                    nameKey: nil))
        }
        try await eventually { server.asked.count == 2 }
        #expect(Set(server.asked.map(\.title)) == ["Tide", "Shore"])
    }

    // MARK: Signing out

    @Test func nothingPlaysAfterSigningOut() async throws {
        core.answers.songsOnServer = [.fake("s1")]
        core.answers.holdsLookups = true
        try await started()
        news(ready())
        try await eventually { core.journal.all.contains("look up s1") }
        requests.close()
        core.answers.holdsLookups = false
        try await Task.sleep(for: .milliseconds(100))
        #expect(world.played.isEmpty && world.said.isEmpty && requests.slot(of: tide) == .get && requests.folder == .unknown)
    }

    @Test func aLateAnswerAfterSigningOutChangesNothing() async throws {
        server.holds = true
        requests.press(tide)
        try await eventually { server.asked.count == 1 }
        requests.close()
        server.holds = false
        try await Task.sleep(for: .milliseconds(50))
        #expect(requests.slot(of: tide) == .get && world.said.isEmpty)
    }

    private func song(_ title: String, id: String = "s") -> FfiTrack {
        var song = FfiTrack.fake(id)
        song.title = title
        return song
    }

    private func album(_ title: String, songs: Int64) -> FfiAlbum {
        var album = FfiAlbum.fake("a")
        album.name = title
        album.songCount = songs
        album.libraryKey = FfiOnlineAlbumMatch.fake(title).libraryKey
        return album
    }
}
