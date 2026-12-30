import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct CatalogServerTests {
    private func server(_ bench: ServerBench) -> CatalogServer {
        CatalogServer(session: bench.session, connection: bench.connection)
    }

    private func failure<T>(_ work: () async throws -> T) async -> (any Error)? {
        do { _ = try await work(); return nil } catch { return error }
    }

    private static let started = #"""
        {"request_id":"r1","status":{"kind":"started","batch_id":"b1","job_id":"j1","backend_ids":["slskd"]}}
        """#

    @Test func asksForASong() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/acquire-and-play"] = Self.started
        let song = SongRequest(artist: "Static Harbor", title: "Tide", album: "Morning", recordingID: "m1", seconds: 201, plays: true)
        _ = try await server(bench).ask(for: song)
        let request = try #require(bench.server.requests.first)
        #expect(request.method == "POST" && request.headers["Cookie"] == "auth_token=abc")
        #expect(request.headers["Content-Type"] == "application/json")
        let sent = try #require(request.json["req"] as? NSDictionary)
        #expect(
            sent == [
                "artist": "Static Harbor", "title": "Tide", "prefer_fast": true, "play_now": true, "album": "Morning",
                "recording_mbid": "m1", "duration_s": 201,
            ])
    }

    @Test func saysWhereInTheCatalogASongIs() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/acquire-and-play"] = Self.started
        let song = SongRequest(
            artist: "A", title: "T", releaseID: "r", catalogKey: "mb:track:r:t", disc: 2, position: 7, plays: false)
        _ = try await server(bench).ask(for: song)
        let sent = try #require(bench.server.requests.first?.json["req"] as? NSDictionary)
        #expect(
            sent == [
                "artist": "A", "title": "T", "prefer_fast": false, "play_now": false, "release_mbid": "r", "key": "mb:track:r:t", "disc": 2,
                "position": 7,
            ])
    }

    @Test func leavesOutWhatIsNotKnown() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/acquire-and-play"] = Self.started
        let song = SongRequest(artist: "A", title: "T", album: " ", recordingID: "", seconds: 0, plays: false)
        _ = try await server(bench).ask(for: song)
        let sent = try #require(bench.server.requests.first?.json["req"] as? NSDictionary)
        #expect(sent == ["artist": "A", "title": "T", "prefer_fast": false, "play_now": false])
    }

    @Test func readsOwnedAndStarted() async throws {
        let bench = try await ServerBench()
        let song = SongRequest(artist: "A", title: "T", plays: true)
        bench.replies["/api/acquire-and-play"] = Self.started
        #expect(try await server(bench).ask(for: song) == .started(request: "r1", batch: "b1", job: "j1"))
        bench.replies["/api/acquire-and-play"] = #"""
            {"request_id":"r2","status":{"kind":"already_owned","navidrome_song_id":"s9","codec":"flac","is_lossy":false}}
            """#
        #expect(try await server(bench).ask(for: song) == .owned(songID: "s9"))
    }

    @Test func readsARefusal() async throws {
        let bench = try await ServerBench()
        bench.replies.set(
            "/api/acquire-and-play",
            .init(
                status: 400,
                body: #"""
                    {"message":"secret","data":{"ServerError":{"message":"secret","code":400,"details":{
                    "code":"search_no_results","stage":"source_search","retry":"other_query","message":"secret"}}}}
                    """#))
        let error = await failure { try await server(bench).ask(for: SongRequest(artist: "A", title: "T", plays: true)) }
        #expect((error as? DownloadRefused)?.problem == .notFound)
        #expect(bench.server.requests.count == 1)
    }

    /// The text of a proxy or of the server is never shown.
    @Test func anotherErrorSaysOnlyItsNumber() async throws {
        let bench = try await ServerBench()
        bench.replies.set("/api/acquire-and-play", .init(status: 502, body: "/music/secret"))
        let error = try #require(
            await failure { try await server(bench).ask(for: SongRequest(artist: "A", title: "T", plays: true)) })
        #expect(plainText(error) == "The server answered with error 502.")
        #expect(bench.server.requests.count == 1)
    }

    @Test func aWebPageMeansNotOffered() async throws {
        let bench = try await ServerBench()
        let error = await failure { try await server(bench).ask(for: SongRequest(artist: "A", title: "T", plays: true)) }
        #expect(error as? SignInError == .notOffered)
        #expect(await failure { try await server(bench).hasFolder() } as? SignInError == .notOffered)
    }

    @Test func knowsWhetherThereIsAFolder() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/folder"] = "null"
        #expect(try await server(bench).hasFolder() == false)
        bench.replies["/api/folder"] = #"{"id":"f1","name":"Music","path":"/music/alice","user_id":"u1"}"#
        #expect(try await server(bench).hasFolder())
    }

    @Test func readsEditions() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/metadata/editions"] = #"""
            [{"id":"e1","title":"Morning","year":"2009","country":"GB","disambiguation":"Remastered","track_count":17,"format":"2xCD",
              "date":"2009-05-10","barcode":"0012345678905"},
             {"id":"e2","title":"Morning","track_count":12}]
            """#
        let editions = try await server(bench).editions(group: nil, artist: "Static Harbor", title: "Morning")
        #expect(
            editions == [
                Edition(
                    id: "e1", title: "Morning", year: "2009", country: "GB", disambiguation: "Remastered", format: "2xCD",
                    trackCount: 17, date: "2009-05-10", barcode: "0012345678905"),
                Edition(id: "e2", title: "Morning", year: nil, country: nil, disambiguation: nil, format: nil, trackCount: 12),
            ])
        #expect(bench.server.requests.first?.json["input"] as? NSDictionary == ["artist": "Static Harbor", "title": "Morning"])
        _ = try await server(bench).editions(group: "g1", artist: "Static Harbor", title: "Morning")
        #expect(
            bench.server.requests.last?.json["input"] as? NSDictionary == ["id": "g1", "artist": "Static Harbor", "title": "Morning"])
    }

    @Test func asksNothingInOfflineOnly() async throws {
        let bench = try await ServerBench()
        bench.connection.settings.isOfflineOnly = true
        let server = server(bench)
        let errors = [
            await failure { try await server.ask(for: SongRequest(artist: "A", title: "T", plays: true)) },
            await failure { try await server.hasFolder() },
            await failure { try await server.editions(group: nil, artist: "A", title: "T") },
        ]
        for error in errors {
            guard case FfiError.Offline? = error else { Issue.record("\(String(describing: error))"); continue }
        }
        #expect(bench.server.requests.isEmpty)
    }

    @Test func aLostSessionEndsTheSession() async throws {
        let bench = try await ServerBench()
        bench.replies.set("/api/acquire-and-play", .init(status: 401))
        let error = await failure { try await server(bench).ask(for: SongRequest(artist: "A", title: "T", plays: true)) }
        #expect(error as? SignInError == .sessionEnded)
        guard case .ended = bench.session.state else { Issue.record("still signed in"); return }
    }

    @Test func keepsTheTokenFromOtherServers() async throws {
        let bench = try await ServerBench()
        let other = StubServer(.init(body: Self.started))
        bench.replies.set(
            "/api/acquire-and-play",
            .init(status: 302, headers: ["Location": other.url.absoluteString + "/api/acquire-and-play"]))
        #expect(await failure { try await server(bench).ask(for: SongRequest(artist: "A", title: "T", plays: true)) } != nil)
        #expect(other.requests.isEmpty)
    }
}
