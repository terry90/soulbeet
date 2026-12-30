import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PlaylistServerTests {
    static let saved = #"{"id":"p9","name":"Late Drive","comment":"For the road","public":true,"song_count":1,"duration":200}"#

    private func server(_ bench: ServerBench) -> PlaylistServer {
        PlaylistServer(writer: ServerWriter(session: bench.session, connection: bench.connection))
    }

    private func sent(_ bench: ServerBench) -> NSDictionary? { bench.server.requests.last?.json as NSDictionary? }

    @Test func createSendsNameCommentAndPublic() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/playlists/create"] = Self.saved
        let made = try await server(bench).create(name: "Late Drive", comment: "For the road", isPublic: true, songIDs: ["s1"])
        #expect(made == SavedPlaylist(id: "p9", name: "Late Drive", songCount: 1))
        #expect(bench.server.requests.last?.method == "POST")
        #expect(sent(bench) == ["name": "Late Drive", "comment": "For the road", "public": true, "song_ids": ["s1"]])
        _ = try await server(bench).create(name: "Late Drive", comment: " ", isPublic: false, songIDs: [])
        #expect(sent(bench) == ["name": "Late Drive", "public": false, "song_ids": [String]()])
    }

    @Test func updateSendsOnlyWhatChanged() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/playlists/update"] = Self.saved
        try await server(bench).update(id: "p9", name: "Late Drive", comment: nil, isPublic: nil)
        #expect(sent(bench) == ["playlist_id": "p9", "name": "Late Drive"])
        // An empty description takes the old one away.
        try await server(bench).update(id: "p9", name: nil, comment: "", isPublic: nil)
        #expect(sent(bench) == ["playlist_id": "p9", "comment": ""])
        try await server(bench).update(id: "p9", name: nil, comment: nil, isPublic: true)
        #expect(sent(bench) == ["playlist_id": "p9", "public": true])
    }

    /// Only the music server knows it.
    @Test func looksUpWhichPlaylistsArePublic() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/client/bootstrap"] = #"{"user_id":"u1","navidrome":{"base_url":"/api/navidrome-proxy","username":"alice","subsonic_salt":"salt","subsonic_token":"made+up","api_version":"1.16.1","client_name":"Soulbeet"}}"#
        bench.replies["/api/navidrome-proxy/rest/getPlaylists"] = #"{"subsonic-response":{"status":"ok","playlists":{"playlist":[{"id":"p1","name":"A","public":true},{"id":"p2","name":"B","public":false},{"id":"p3","name":"C"}]}}}"#
        #expect(try await server(bench).visibility() == ["p1": true, "p2": false, "p3": false])
        let query = try #require(bench.server.requests.last?.url.query(percentEncoded: false))
        #expect(query == "c=Soulbeet&f=json&s=salt&t=made+up&u=alice&v=1.16.1")
        bench.replies["/api/client/bootstrap"] = #"{"user_id":"u1","navidrome":null}"#
        await #expect(throws: SignInError.noMusicServer) { try await server(bench).visibility() }
    }

    @Test func deleteReadsNull() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/playlists/delete"] = "null"
        try await server(bench).delete(id: "p9")
        #expect(sent(bench) == ["playlist_id": "p9"])
        // An older server answers with its website.
        bench.replies["/api/playlists/delete"] = "<!DOCTYPE html><html></html>"
        await #expect(throws: SignInError.notOffered) { try await server(bench).delete(id: "p9") }
    }

    @Test func addSendsTheSongsInOrder() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/playlists/add-tracks"] = Self.saved
        try await server(bench).add(songIDs: ["s2", "s1", "s2"], to: "p9")
        #expect(sent(bench) == ["playlist_id": "p9", "song_ids": ["s2", "s1", "s2"]])
    }

    /// Only the entry at one place, and only if the list is still the same.
    @Test func removeSendsThePlaceAndTheList() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/playlists/edit-entry"] = Self.saved
        try await server(bench).removeEntry(of: "p9", expected: ["a", "b", "a"], at: 2)
        #expect(sent(bench) == ["playlist_id": "p9", "expected_song_ids": ["a", "b", "a"], "from": 2])
    }

    @Test func offlineOnlyAsksNothing() async throws {
        let bench = try await ServerBench()
        bench.connection.settings.isOfflineOnly = true
        await #expect(throws: FfiError.self) { try await server(bench).delete(id: "p9") }
        #expect(bench.server.requests.isEmpty)
    }

    @Test func aRefusalHasItsCode() async throws {
        let bench = try await ServerBench()
        bench.replies.set("/api/playlists/create", .refusal("playlist_name_taken"))
        do {
            _ = try await server(bench).create(name: "A", comment: "", isPublic: false, songIDs: [])
            Issue.record("It must be refused.")
        } catch let refusal as ServerRefusal {
            #expect(refusal.code == "playlist_name_taken" && plainText(refusal) == "You already have a playlist with this name.")
        }
        #expect(ServerRefusal(status: 502, body: Data("/music/secret".utf8)).code == nil)
        #expect(plainText(ServerRefusal(status: 502, body: Data("/music/secret".utf8))) == "The server answered with error 502.")
    }
}

extension StubServer.Reply {
    static func refusal(_ code: String, status: Int = 400) -> StubServer.Reply {
        .init(
            status: status,
            body: #"{"message":"secret","data":{"ServerError":{"message":"secret","code":400,"details":{"code":"\#(code)","stage":"playlist","retry":"not_retryable","message":"secret"}}}}"#)
    }
}
