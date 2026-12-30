import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
private final class FakePlaylists: PlaylistAsking {
    var asked: [String] = []
    var error: (any Error)?
    var isSlow = false

    private func ask(_ line: String) async throws {
        asked.append(line)
        if isSlow { try await Task.sleep(for: .milliseconds(30)) }
        if let error { throw error }
    }

    func create(name: String, comment: String, isPublic: Bool, songIDs: [String]) async throws -> SavedPlaylist {
        try await ask("create \(name)|\(comment)|\(isPublic)|\(songIDs.joined(separator: ","))")
        return SavedPlaylist(id: "new", name: name, songCount: songIDs.count)
    }
    func update(id: String, name: String?, comment: String?, isPublic: Bool?) async throws {
        try await ask("update \(id) \(name ?? "nil")|\(comment ?? "nil")\(isPublic.map { "|\($0)" } ?? "")")
    }
    var visible = ["Late Drive": true]
    func visibility() async throws -> [String: Bool] {
        let answer = visible
        try await ask("visibility")
        return answer
    }
    func delete(id: String) async throws { try await ask("delete \(id)") }
    func add(songIDs: [String], to id: String) async throws { try await ask("add \(songIDs.count) \(songIDs[0]) to \(id)") }
    func removeEntry(of id: String, expected: [String], at place: Int) async throws {
        try await ask("remove \(id) \(expected.joined(separator: ",")) \(place)")
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PlaylistEditorTests {
    private let server = FakePlaylists()

    private func editor(synced: @escaping () -> Void = {}) -> PlaylistEditor {
        PlaylistEditor(server: server, username: { "Alice" }, sync: { synced() })
    }

    private static func playlist(kind: String = "user", owner: String? = "alice", isSmart: Bool = false) -> FfiPlaylist {
        var playlist = FfiPlaylist.own("Late Drive")
        (playlist.kind, playlist.owner, playlist.isSmart) = (kind, owner, isSmart)
        return playlist
    }

    @Test func onlyOwnPlaylistsCanBeEdited() {
        let editor = editor()
        #expect(editor.canEdit(Self.playlist()) && editor.canEdit(Self.playlist(owner: "ALICE")))
        #expect(editor.canEdit(Self.playlist(owner: nil)) && editor.canEdit(Self.playlist(owner: "")))
        #expect(!editor.canEdit(Self.playlist(owner: "bob")) && !editor.canEdit(Self.playlist(isSmart: true)))
        #expect(!editor.canEdit(Self.playlist(kind: "moment")) && !editor.canEdit(Self.playlist(kind: "smart")))
        #expect(!editor.canEdit(nil))
        #expect(!PlaylistEditor(server: server, username: { nil }, sync: {}).canEdit(Self.playlist()))
    }

    @Test func aNewPlaylistIsInTheLibraryAfterwards() async {
        var syncs = 0
        let editor = editor { syncs += 1 }
        #expect(await editor.create(name: " Late Drive ", comment: "For the road\n", isPublic: true)?.id == "new")
        #expect(server.asked == ["create Late Drive|For the road|true|"] && syncs == 1 && editor.failure == nil && !editor.isSending)
    }

    @Test func aNameHas255Letters() async {
        let editor = editor()
        #expect(!editor.isUsable(name: "  ") && editor.isUsable(name: String(repeating: "é", count: 255)))
        #expect(!editor.isUsable(name: String(repeating: "a", count: 256)))
        #expect(await editor.create(name: " ", comment: "", isPublic: false) == nil)
        #expect(server.asked.isEmpty)
    }

    @Test func aTakenNameIsSaid() async {
        server.error = ServerRefusal(status: 400, body: Data(StubServer.Reply.refusal("playlist_name_taken").body.utf8))
        var syncs = 0
        let editor = editor { syncs += 1 }
        #expect(await editor.create(name: "A", comment: "", isPublic: false) == nil)
        #expect(editor.failure == "You already have a playlist with this name." && syncs == 0)
        server.error = nil
        #expect(await editor.create(name: "B", comment: "", isPublic: false) != nil && editor.failure == nil)
    }

    @Test func aSecondPressSendsNothing() async {
        server.isSlow = true
        let editor = editor()
        async let first = editor.create(name: "A", comment: "", isPublic: false)
        async let second = editor.create(name: "A", comment: "", isPublic: false)
        let made = await [first, second].compactMap(\.self)
        #expect(made.count == 1 && server.asked.count == 1)
    }

    /// The server may have done it. The library tells.
    @Test func withoutAnAnswerItSyncsAndDoesNotRepeat() async {
        server.error = URLError(.timedOut)
        var syncs = 0
        let editor = editor { syncs += 1 }
        #expect(await editor.create(name: "A", comment: "", isPublic: false) == nil)
        #expect(server.asked.count == 1 && syncs == 1)
        #expect(editor.failure == "The server did not answer. Look in your playlists before you try again.")
    }

    @Test func changesSendOnlyWhatIsNew() async {
        let editor = editor()
        var playlist = Self.playlist()
        playlist.comment = "Old"
        #expect(await editor.change(playlist, name: "Late Drive", comment: " Old "))
        #expect(server.asked.isEmpty)
        #expect(await editor.change(playlist, name: "Early Drive", comment: "Old"))
        #expect(await editor.change(playlist, name: "Late Drive", comment: ""))
        #expect(server.asked == ["update Late Drive Early Drive|nil", "update Late Drive nil|"])
    }

    @Test func aPlaylistBecomesPublicAfterwards() async {
        var syncs = 0
        let editor = editor { syncs += 1 }
        #expect(editor.isPublic(Self.playlist()) == nil)
        #expect(await editor.lookUpVisibility() && editor.isPublic(Self.playlist()) == true)
        // The library on this phone does not know it, so there is nothing to read again.
        #expect(await editor.change(Self.playlist(), name: "Late Drive", comment: "", isPublic: false))
        #expect(server.asked == ["visibility", "update Late Drive nil|nil|false"] && syncs == 0)
        #expect(editor.isPublic(Self.playlist()) == false)
        #expect(await editor.change(Self.playlist(), name: "Early Drive", comment: "", isPublic: true) && syncs == 1)
        // What is known stays while the server cannot be reached.
        server.error = URLError(.notConnectedToInternet)
        #expect(await editor.lookUpVisibility() == false && editor.isPublic(Self.playlist()) == true && editor.failure == nil)
        #expect(await editor.change(Self.playlist(), name: "Late Drive", comment: "", isPublic: false) == false)
        #expect(editor.isPublic(Self.playlist()) == true)
        editor.close()
        #expect(editor.isPublic(Self.playlist()) == nil)
    }

    @Test func aLateAnswerDoesNotUndoAChange() async {
        let editor = editor()
        server.isSlow = true
        async let look = editor.lookUpVisibility()
        while server.asked.isEmpty { await Task.yield() }
        #expect(await editor.change(Self.playlist(), name: "Late Drive", comment: "", isPublic: false))
        _ = await look
        #expect(editor.isPublic(Self.playlist()) == false)
    }

    @Test func aNewPlaylistIsKnownAtOnce() async {
        let editor = editor()
        _ = await editor.create(name: "New", comment: "", isPublic: true)
        var made = Self.playlist()
        made.id = "new"
        #expect(editor.isPublic(made) == true)
    }

    @Test func aDeletedPlaylistIsGoneAtOnce() async {
        var deleted: [String] = [], isSynced = false
        let editor = editor { isSynced = true }
        editor.onDeleted = {
            #expect(!isSynced)
            deleted.append($0)
        }
        #expect(await editor.delete(Self.playlist()))
        #expect(server.asked == ["delete Late Drive"] && deleted == ["Late Drive"] && isSynced)
        server.error = SignInError.server(500)
        var other = Self.playlist()
        other.id = "other"
        #expect(await !editor.delete(other))
        #expect(deleted == ["Late Drive"] && editor.failure == "The server answered with error 500.")
    }

    @Test func findsThePlaceOnTheServer() {
        let order = ["a", "b", "a", "c"]
        #expect(serverPlace(of: "a", occurrence: 0, in: order) == 0 && serverPlace(of: "a", occurrence: 1, in: order) == 2)
        #expect(serverPlace(of: "a", occurrence: 2, in: order) == nil && serverPlace(of: "x", occurrence: 0, in: order) == nil)
    }

    @Test func theSameSongTwiceIsCountedFromTheStart() {
        let songs = ["a", "b", "a", "a"].enumerated().map { index, id in
            var song = FfiTrack.fake(id)
            song.playCount = Int64(index)
            return song
        }
        for key in [SortKey.recentlyAdded, .title, .artist, .album, .custom] {
            for isReversed in [false, true] {
                let order = ListOrder(key: key, isReversed: isReversed)
                // The number tells which one of them it is.
                let shown = sorted(songs, by: order, given: .oldestFirst)
                for (index, song) in shown.enumerated() where song.id == "a" {
                    let place = serverPlace(of: "a", occurrence: occurrence(at: index, in: shown.map(\.id), sorted: order), in: songs.map(\.id))
                    #expect(place.map(Int64.init) == song.playCount, "\(order)")
                }
            }
        }
    }

    /// The list on the screen can be sorted. The server only knows its own order.
    @Test func removesTheRowOfASortedList() async {
        let editor = editor()
        editor.order = { _ in ["a", "b", "a"] }
        #expect(await editor.remove("a", occurrence: 1, from: "p1"))
        #expect(server.asked == ["remove p1 a,b,a 2"])
        #expect(await !editor.remove("x", occurrence: 0, from: "p1"))
        #expect(server.asked.count == 1 && editor.failure == "This playlist has changed. Try again.")
    }

    @Test func aChangedPlaylistIsReadAgain() async {
        server.error = ServerRefusal(status: 400, body: Data(StubServer.Reply.refusal("playlist_changed").body.utf8))
        var syncs = 0
        let editor = editor { syncs += 1 }
        editor.order = { _ in ["a"] }
        #expect(await !editor.remove("a", occurrence: 0, from: "p1"))
        #expect(syncs == 1 && server.asked.count == 1 && editor.failure == "This playlist has changed. Try again.")
    }

    @Test func aSongThatIsThereAsksFirst() async {
        let editor = editor()
        editor.order = { _ in ["a", "b"] }
        #expect(await editor.alreadyThere(["b", "c"], in: "p1") == 1)
        #expect(await editor.alreadyThere(["c"], in: "p1") == 0)
        #expect(server.asked.isEmpty)
    }

    /// The server takes 1000 at a time.
    @Test func moreThan1000GoInParts() async {
        var syncs = 0
        let editor = editor { syncs += 1 }
        let ids = (0..<2300).map { "s\($0)" }
        #expect(await editor.add(ids, to: "p1"))
        #expect(server.asked == ["add 1000 s0 to p1", "add 1000 s1000 to p1", "add 300 s2000 to p1"] && syncs == 1)
        server.asked = []
        #expect(await editor.create(name: "Big", comment: "", isPublic: false, songIDs: ids) != nil)
        #expect(server.asked.map { $0.prefix(12) } == ["create Big||", "add 1000 s10", "add 300 s200"] && syncs == 2)
    }

    /// Another device may have been first.
    @Test func deletingWhatIsGoneIsFine() async {
        server.error = ServerRefusal(status: 400, body: Data(StubServer.Reply.refusal("playlist_not_found").body.utf8))
        #expect(await editor().delete(Self.playlist()))
    }
}
