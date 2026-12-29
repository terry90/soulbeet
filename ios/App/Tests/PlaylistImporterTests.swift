import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PlaylistImporterTests {
    static let preview = #"""
        {"platform":"you_tube_music","source_url":"https://example.org/p","title":"Late Drive","truncated_note":"cut","library_checked":true,"tracks":[
        {"index":0,"artist":"Ann","title":"Tide","album":"Sea","duration_s":200,"recording_mbid":"m1","match_status":"in_library","matched_song_id":"s1"},
        {"index":1,"artist":"Bo","title":"Sand","match_status":"fuzzy","matched_label":"Bo - Sand (Live)"},
        {"index":2,"artist":"Cy","title":"Salt","match_status":"missing"},
        {"index":3,"artist":"Di","title":"Foam","match_status":"missing","lookup_failed":true},
        {"index":4,"artist":"Ed","title":"Reef","match_status":"another"}]}
        """#
    static let result = #"""
        {"batch_id":"b1","playlist_id":"p9","playlist_name":"Late Drive","already_in_library":1,"queued_for_download":1,"already_running":0,"refused":2,
        "outcomes":[{"position":0,"status":"in_library"},{"position":1,"status":"refused","reason":"download_limit","can_retry":true},
        {"position":2,"status":"queued"},{"position":3,"status":"refused","reason":"other"}]}
        """#

    private func importer(_ bench: ServerBench, synced: @escaping () -> Void = {}) -> PlaylistImporter {
        PlaylistImporter(
            server: PlaylistServer(writer: ServerWriter(session: bench.session, connection: bench.connection)), userID: { "u1" },
            sync: { synced() })
    }

    private func reviewing(_ bench: ServerBench) async throws -> PlaylistImporter {
        bench.replies["/api/playlists/import/preview"] = Self.preview
        let importer = importer(bench)
        importer.link = " https://example.org/p "
        await importer.look()
        try #require(importer.preview != nil)
        return importer
    }

    private func sent(_ bench: ServerBench, _ path: String) -> [[String: Any]] {
        bench.server.requests.filter { $0.url.path() == "/api/playlists/import/\(path)" }.map(\.json)
    }

    @Test func readsThePreview() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        #expect(sent(bench, "preview") as NSArray == [["url": "https://example.org/p"]])
        let preview = try #require(importer.preview)
        #expect(preview.service == "YouTube Music" && preview.truncatedNote != nil && importer.name == "Late Drive")
        #expect(preview.tracks.map(\.match) == [.owned, .similar("Bo - Sand (Live)"), .missing, .unchecked, .missing])
        bench.replies["/api/playlists/import/preview"] = Self.preview.replacing("you_tube_music", with: "tape")
        await importer.look()
        #expect(importer.preview?.service == nil)
    }

    @Test func everythingIsChosenAtFirst() async throws {
        let importer = try await reviewing(ServerBench())
        #expect(importer.chosen == [0, 1, 2, 3, 4] && importer.canStart)
        #expect(importer.summary == "1 in your library · 1 to check · 2 to download · 1 not checked")
        importer.chosen = [0]
        #expect(importer.summary == "1 in your library")
        importer.chosen = []
        #expect(!importer.canStart)
        importer.chosen = [0]
        importer.name = " "
        #expect(!importer.canStart)
    }

    @Test func sendsTheChosenSongsInOrder() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        bench.replies["/api/playlists/import/commit"] = Self.result
        importer.chosen = [2, 0]
        importer.name = " Night "
        await importer.start()
        let body = try #require(sent(bench, "commit").first)
        #expect(body["expected_user_id"] as? String == "u1")
        let order = try #require(body["req"] as? [String: Any])
        #expect(order["target"] as? NSDictionary == ["kind": "create", "name": "Night", "allow_duplicate_name": false])
        #expect((order["request_id"] as? String)?.isEmpty == false)
        #expect(
            order["tracks"] as? NSArray == [
                ["artist": "Ann", "title": "Tide", "album": "Sea", "duration_s": 200, "recording_mbid": "m1"], ["artist": "Cy", "title": "Salt"],
            ])
        #expect(importer.result?.playlistId == "p9")
    }

    /// The server answers the same request from the first import.
    @Test func aLostAnswerIsAskedForWithTheSameID() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        // Nobody answers there.
        bench.replies.set("/api/playlists/import/commit", .init(status: 504, body: ""))
        await importer.start()
        #expect(importer.isUnsure && sent(bench, "commit").count == 1)
        // What is changed meanwhile must not make it another import.
        importer.name = "Another"
        bench.replies["/api/playlists/import/commit"] = Self.result
        await importer.start()
        #expect(sent(bench, "commit").count == 2 && sent(bench, "commit")[0] as NSDictionary == sent(bench, "commit")[1] as NSDictionary)
        #expect(importer.result != nil && !importer.isUnsure)
    }

    /// Nothing says that the first one did not start, so it must not become a second import.
    @Test func aFailedRetryStaysUnsure() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        bench.replies.set("/api/playlists/import/commit", .init(status: 504, body: ""))
        await importer.start()
        bench.replies.set("/api/playlists/import/commit", .init(status: 401, body: ""))
        await importer.start()
        #expect(importer.isUnsure)
    }

    /// The import worked, but this version cannot read the answer.
    @Test func anUnreadableAnswerIsUnsure() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        bench.replies["/api/playlists/import/commit"] = "{}"
        await importer.start()
        #expect(importer.isUnsure && importer.result == nil)
    }

    @Test func aTakenNameStaysInTheReview() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        bench.replies.set("/api/playlists/import/commit", .refusal("playlist_name_taken"))
        await importer.start()
        #expect(importer.preview != nil && importer.result == nil && !importer.isUnsure)
        #expect(importer.problem == "You already have a playlist with this name.")
        bench.replies["/api/playlists/import/commit"] = Self.result
        importer.name = "Night"
        await importer.start()
        let orders = sent(bench, "commit").compactMap { $0["req"] as? [String: Any] }
        #expect(orders.count == 2 && orders[0]["request_id"] as? String != orders[1]["request_id"] as? String)
    }

    @Test(arguments: [
        ("invalid_input", "This link does not lead to a public playlist with songs."),
        ("unknown_handle", "This link does not lead to a public playlist with songs."),
        ("metadata_unavailable", "The music service does not answer. Try again in a moment."),
        ("navidrome_not_linked", "Link your Navidrome account on the Soulbeet website first."),
        ("something", "The server answered with error 400."),
    ])
    func aWrongLinkStaysInItsField(code: String, text: String) async throws {
        let bench = try await ServerBench()
        bench.replies.set("/api/playlists/import/preview", .refusal(code))
        let importer = importer(bench)
        importer.link = "https://example.org/p"
        await importer.look()
        #expect(importer.problem == text && importer.preview == nil && importer.link == "https://example.org/p")
    }

    @Test func anEmptyLinkAsksNothing() async throws {
        let bench = try await ServerBench()
        let importer = importer(bench)
        importer.link = "  "
        await importer.look()
        #expect(bench.server.requests.isEmpty)
    }

    @Test func aFolderIsNeeded() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        bench.replies.set("/api/playlists/import/commit", .refusal("folder_required"))
        await importer.start()
        #expect(importer.problem == "Choose a music folder on the Soulbeet website first.")
    }

    @Test func closingDropsTheAnswer() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/playlists/import/preview"] = Self.preview
        let importer = importer(bench)
        importer.link = "https://example.org/p"
        async let looking: Void = importer.look()
        await Task.yield()
        importer.close()
        await looking
        #expect(importer.preview == nil && importer.link.isEmpty && !importer.isBusy)
    }

    @Test func refusedSongsCanBeTriedAgain() async throws {
        let bench = try await ServerBench()
        let importer = try await reviewing(bench)
        bench.replies["/api/playlists/import/commit"] = Self.result
        importer.chosen = [0, 2, 3, 4]
        await importer.start()
        #expect(importer.refused.map(\.track.title) == ["Salt", "Reef"])
        #expect(importer.refused.map(\.reason) == ["You have too many unfinished downloads.", "Soulbeet could not start this song."])
        bench.replies["/api/playlists/import/retry-refused"] = #"[{"position":1,"status":"queued"}]"#
        await importer.retry()
        let body = try #require(sent(bench, "retry-refused").first?["req"] as? NSDictionary)
        #expect(body == ["batch_id": "b1", "tracks": [["position": 1, "artist": "Cy", "title": "Salt"]]])
        #expect(importer.refused.map(\.track.title) == ["Reef"] && importer.result?.queuedForDownload == 2 && !importer.canRetry)
    }

    @Test func theLibraryFollows() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/playlists/import/preview"] = Self.preview
        bench.replies["/api/playlists/import/commit"] = Self.result
        var syncs = 0
        let importer = importer(bench) { syncs += 1 }
        importer.link = "https://example.org/p"
        await importer.look()
        #expect(syncs == 0)
        await importer.start()
        #expect(syncs == 1)
    }
}
