import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class DeletingTests {
    private let bench: ServerBench
    private let library: LibraryStore
    private let edits: EditService
    private let deleting: Deleting
    private let defaults: UserDefaults
    private let name = "DeletingTests-\(UUID().uuidString)"
    private var told: [String] = []
    private var syncs = 0
    private var gone: [String] = []
    private let song = FfiTrack.fake("s1")
    private let album = FfiAlbum.fake("al1", artist: "x", cover: nil, created: "2026-12-01")

    private static let free = #"{"song_id":"s1","is_pending_discovery":false,"can_delete":true,"sole_owner":true,"other_listeners":[],"own_playlists":["Late Drive"],"block_reason":null}"#
    static let shared = #"{"song_id":"s1","is_pending_discovery":false,"can_delete":false,"sole_owner":false,"other_listeners":[{"kind":"other_listener_mark","summary":"/music/secret"}],"own_playlists":[],"block_reason":"/music/secret"}"#
    private static let blocked = #"{"song_id":"s1","is_pending_discovery":false,"can_delete":false,"sole_owner":false,"other_listeners":[],"own_playlists":[],"block_reason":"/music/secret"}"#
    private static func result(_ action: String) -> String {
        #"{"song_id":"s1","action":"\#(action)","promoted_discovery":false,"deleted_from_disk":true,"archival_upgrade_queued":false,"message":"/music/secret"}"#
    }
    private static func refusal(_ code: String) -> String {
        #"{"message":"m","code":409,"data":{"ServerError":{"message":"/music/secret","code":409,"details":{"code":"\#(code)"}}}}"#
    }
    /// Two songs of ten belong to someone else, too.
    static func album(free: Int, shared: Int) -> String {
        let rows = (0..<free + shared).map {
            #"{"song_id":"s\#($0)","title":"T","can_delete":\#($0 < free),"is_pending_discovery":false,"protected_by_other_listener":\#($0 >= free),"block_reason":null}"#
        }
        return #"{"album_id":"al1","album_name":"Sea","artist":"Ann","total_tracks":\#(free + shared),"deletable_tracks":\#(free),"pending_discovery_tracks":0,"protected_tracks":\#(shared),"hard_blocked_tracks":0,"deletable_bytes":5000000,"other_listeners":[],"own_playlists":["Late Drive"],"block_reasons":[],"tracks":[\#(rows.joined(separator: ","))]}"#
    }

    init() async throws {
        bench = try await ServerBench()
        bench.core.answers.songs = (0..<10).map { .fake("s\($0)") }
        defaults = try #require(UserDefaults(suiteName: name))
        let core = bench.core
        library = LibraryStore { core }
        weak var owner: DeletingTests?
        edits = EditService(library: library, defaults: defaults, answerLimit: .milliseconds(100), tell: { owner?.told.append($0) }) { core }
        deleting = Deleting(
            server: DeleteServer(reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection)),
            library: library, edits: edits, connection: bench.connection, undoTime: .milliseconds(150),
            tell: { owner?.told.append($0) }, sync: { owner?.syncs += 1 })
        owner = self
        deleting.onDeleted = { owner?.gone += $1 }
        bench.replies["/api/curation/guard-preview/s1"] = Self.free
        bench.replies["/api/curation/drop"] = Self.result("deleted_from_library")
    }

    isolated deinit { defaults.removePersistentDomain(forName: name) }

    private var posts: [NSDictionary] { bench.server.requests.filter { $0.method == "POST" }.compactMap { $0.json["req"] as? NSDictionary } }
    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(told)", sourceLocation: line)
    }
    private func pause() async throws { try await Task.sleep(for: .milliseconds(250)) }
    private func ask() async throws {
        deleting.ask(song)
        try await eventually { self.deleting.question != nil }
    }

    @Test func nothingIsSentBeforeTheAnswer() async throws {
        try await ask()
        #expect(deleting.question?.kind == .deleteSong && deleting.question?.playlists == ["Late Drive"])
        try await pause()
        #expect(posts.isEmpty)
        deleting.answer(false)
        try await pause()
        #expect(posts.isEmpty && deleting.leaving == nil && library.hidden.isEmpty)
    }

    @Test func undoSendsNothing() async throws {
        try await ask()
        deleting.answer(true)
        #expect(deleting.leaving?.target == .song(song) && library.hidden == ["s1"])
        deleting.undo()
        try await pause()
        #expect(posts.isEmpty && library.hidden.isEmpty && gone.isEmpty)
    }

    @Test func afterFiveSecondsItIsDeletedOnce() async throws {
        try await ask()
        deleting.answer(true)
        try await eventually { self.syncs == 1 }
        #expect(posts == [["song_id": "s1", "confirm_delete": true]] && gone == ["s1"])
        // The next sync may still list it.
        #expect(library.hidden == ["s1"] && deleting.leaving == nil)
        try await pause()
        #expect(posts.count == 1)
    }

    @Test func leavingTheAppSendsAtOnce() async throws {
        try await ask()
        deleting.answer(true)
        await deleting.send()
        #expect(posts.count == 1)
        try await pause()
        #expect(posts.count == 1)
    }

    @Test func signingOutSendsFirst() async throws {
        try await ask()
        deleting.answer(true)
        await deleting.close()
        #expect(posts.count == 1 && deleting.question == nil)
    }

    @Test func aSecondDeleteSendsTheFirst() async throws {
        bench.replies["/api/curation/guard-preview/s2"] = Self.free.replacing("s1", with: "s2")
        try await ask()
        deleting.answer(true)
        deleting.ask(FfiTrack.fake("s2"))
        try await eventually { self.deleting.question != nil }
        deleting.answer(true)
        try await eventually { self.posts.count == 2 }
        #expect(posts.map { $0["song_id"] as? String } == ["s1", "s2"])
    }

    /// If nobody else used it by then, the server would delete the file.
    @Test func aSharedSongIsNeverSentToDrop() async throws {
        bench.replies["/api/curation/guard-preview/s1"] = Self.shared
        bench.core.answers.oneStarOnServer = false
        var song = song
        song.starred = true
        deleting.ask(song)
        try await eventually { self.deleting.question != nil }
        #expect(deleting.question?.kind == .hide(warns: false))
        deleting.answer(true)
        try await eventually { self.told.last == "“\(song.title)” is hidden from your mixes." }
        let changes = bench.core.journal.all.filter { $0.hasPrefix("rate ") || $0.hasPrefix("unstar ") }
        #expect(changes.count == 2 && changes[0].hasPrefix("unstar s1") && changes[1].hasPrefix("rate s1 1"))
        #expect(posts.isEmpty && library.hidden.isEmpty && edits.question == nil)
    }

    @Test(arguments: [true, nil]) func hidingWarnsWhenOneStarDeletes(rule: Bool?) async throws {
        bench.replies["/api/curation/guard-preview/s1"] = Self.shared
        bench.core.answers.oneStarOnServer = rule
        try await ask()
        #expect(deleting.question?.kind == .hide(warns: true))
    }

    @Test func aProtectedFileIsNotAskedAbout() async throws {
        bench.replies["/api/curation/guard-preview/s1"] = Self.blocked
        deleting.ask(song)
        try await eventually { self.told.last?.hasPrefix("Your server does not let you delete") == true }
        #expect(deleting.question == nil && !told.contains { $0.contains("secret") })
    }

    @Test func aSharedAlbumSendsProtectOnly() async throws {
        bench.replies["/api/curation/album-guard-preview/al1"] = Self.album(free: 0, shared: 3)
        bench.replies["/api/curation/drop-album"] = #"{"deleted_song_ids":[]}"#
        bench.core.answers.oneStarOnServer = false
        deleting.ask(album)
        try await eventually { self.deleting.question != nil }
        #expect(deleting.question?.kind == .hide(warns: false))
        deleting.answer(true)
        try await eventually { self.syncs == 1 }
        #expect(posts == [["album_id": "al1", "confirm_delete": true, "protect_only": true]] && gone.isEmpty)
    }

    @Test func aPartlySharedAlbumSaysHowMany() async throws {
        bench.replies["/api/curation/album-guard-preview/al1"] = Self.album(free: 8, shared: 2)
        bench.replies["/api/curation/drop-album"] = #"{"deleted_song_ids":["s0","s1","s2","s3","s4","s5","s6"]}"#
        bench.core.answers.oneStarOnServer = false
        deleting.ask(album)
        try await eventually { self.deleting.question != nil }
        #expect(deleting.question?.kind == .deleteAlbum(count: 8, of: 10, bytes: 5_000_000))
        #expect(deleteTexts(try #require(deleting.question)).message == "Deletes 8 of 10 songs (5 MB) from your server. Others use 2 songs, so they stay, but hidden from your mixes: no hearts, and one star. Also in: Late Drive.")
        deleting.answer(true)
        #expect(library.hidden.count == 8 && library.hiddenAlbums.isEmpty)
        #expect(leavingText(try #require(deleting.leaving)) == "Deleted 8 songs of “\(album.name)”.")
        try await eventually { self.syncs == 1 }
        #expect(posts == [["album_id": "al1", "confirm_delete": true, "protect_only": false]] && gone.count == 7)
        #expect(library.hidden.count == 7 && told.last == "1 song was not deleted.")
    }

    /// The server gives one star to the songs that others use.
    @Test func aPartlySharedAlbumWarnsWhenOneStarDeletes() async throws {
        bench.replies["/api/curation/album-guard-preview/al1"] = Self.album(free: 1, shared: 1)
        bench.core.answers.oneStarOnServer = true
        deleting.ask(album)
        try await eventually { self.deleting.question != nil }
        let text = deleteTexts(try #require(deleting.question)).message
        #expect(text.contains("Others use 1 song, so it stays, but hidden from your mixes: no heart, and one star. Your server may delete songs you rate one star."))
    }

    @Test func aPartlyProtectedAlbumSaysSo() async throws {
        bench.replies["/api/curation/album-guard-preview/al1"] = Self.album(free: 2, shared: 1)
            .replacing(#""protected_by_other_listener":true"#, with: #""protected_by_other_listener":false"#)
        bench.core.answers.oneStarOnServer = true
        deleting.ask(album)
        try await eventually { self.deleting.question != nil }
        let text = deleteTexts(try #require(deleting.question)).message
        #expect(text == "Deletes 2 of 3 songs (5 MB) from your server. Your server protects 1 song. Also in: Late Drive.")
    }

    @Test func aWholeAlbumLeavesTheList() async throws {
        bench.replies["/api/curation/album-guard-preview/al1"] = Self.album(free: 3, shared: 0)
        bench.replies["/api/curation/drop-album"] = #"{"deleted_song_ids":["s0","s1","s2"]}"#
        bench.core.answers.albums = [album]
        deleting.ask(album)
        try await eventually { self.deleting.question != nil }
        deleting.answer(true)
        #expect(try await library.albums().isEmpty)
        deleting.undo()
        #expect(try await library.albums().count == 1 && library.hidden.isEmpty)
    }

    @Test func aFileKeptAfterAllIsSaid() async throws {
        bench.replies["/api/curation/drop"] = Self.result("protected_and_unstarred")
        try await ask()
        deleting.answer(true)
        try await eventually { self.syncs == 1 }
        #expect(told.last == "Kept, because someone else uses it. It is hidden from your mixes." && library.hidden.isEmpty && gone.isEmpty)
    }

    @Test(arguments: [
        ("delete_in_use", "It is being changed right now."), ("delete_daily_limit", "limit for today"),
        ("delete_failed", "could not remove the file"),
    ]) func aRefusalBringsTheSongBack(code: String, text: String) async throws {
        bench.replies.set("/api/curation/drop", .init(status: 409, body: Self.refusal(code)))
        try await ask()
        deleting.answer(true)
        try await eventually { self.syncs == 1 }
        #expect(library.hidden.isEmpty && told.last?.contains(text) == true && !told.contains { $0.contains("secret") } && gone.isEmpty)
    }

    @Test func aLostAnswerIsNotSentAgain() async throws {
        bench.replies.set("/api/curation/drop", .init(status: 502, body: "<html>"))
        try await ask()
        deleting.answer(true)
        try await eventually { self.syncs == 1 }
        try await pause()
        #expect(posts.count == 1 && told.last == "Your server has not said whether it was deleted." && library.hidden.isEmpty)
    }

    @Test func aFailedCheckDeletesNothing() async throws {
        bench.replies.set("/api/curation/guard-preview/s1", .init(status: 500, body: Self.refusal("navidrome_unreachable")))
        deleting.ask(song)
        try await eventually { self.told.last == "Couldn’t check the files. Nothing was deleted." }
        #expect(deleting.question == nil && posts.isEmpty)
    }

    @Test func offlineItIsNotOffered() async throws {
        #expect(deleting.isPossible)
        bench.connection.settings.isOfflineOnly = true
        #expect(!deleting.isPossible)
        deleting.ask(song)
        try await pause()
        #expect(bench.server.requests.isEmpty && deleting.question == nil)
    }

    @Test func aSongThatWaitsHasDropInstead() async throws {
        bench.core.answers.songs[1].isDiscovery = true
        bench.core.answers.triage = [.fake("pick1", song: "s1")]
        await edits.refresh()
        let new = bench.core.answers.songs[1]
        #expect(!deleting.isOffered(for: new) && deleting.isOffered(for: .fake("s2")))
        deleting.ask(new)
        try await pause()
        #expect(bench.server.requests.isEmpty)
    }
}
