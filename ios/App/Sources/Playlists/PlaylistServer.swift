import Foundation

struct SavedPlaylist: Decodable, Equatable, Sendable {
    let id: String
    let name: String
    let songCount: Int
}

@MainActor
protocol PlaylistAsking {
    func create(name: String, comment: String, isPublic: Bool, songIDs: [String]) async throws -> SavedPlaylist
    /// Nil leaves something as it is.
    func update(id: String, name: String?, comment: String?, isPublic: Bool?) async throws
    /// By playlist, whether other listeners see it.
    func visibility() async throws -> [String: Bool]
    func delete(id: String) async throws
    /// At the end. At most 1000.
    func add(songIDs: [String], to id: String) async throws
    /// Takes out one song, if the playlist still holds exactly the `expected` ones.
    func removeEntry(of id: String, expected: [String], at place: Int) async throws
}

struct PlaylistServer: PlaylistAsking {
    let writer: ServerWriter
    private var reader: ServerReader { ServerReader(session: writer.session, connection: writer.connection) }

    func create(name: String, comment: String, isPublic: Bool, songIDs: [String]) async throws -> SavedPlaylist {
        struct Fields: Encodable {
            let name: String
            let comment: String?
            let `public`: Bool
            let song_ids: [String]
        }
        return try await writer.post(
            SavedPlaylist.self, "api/playlists/create",
            Fields(name: name, comment: comment.unlessBlank, public: isPublic, song_ids: songIDs))
    }

    func update(id: String, name: String?, comment: String?, isPublic: Bool?) async throws {
        struct Fields: Encodable {
            let playlist_id: String
            let name, comment: String?
            let `public`: Bool?
        }
        _ = try await writer.post(
            SavedPlaylist.self, "api/playlists/update",
            Fields(playlist_id: id, name: name, comment: comment, public: isPublic))
    }

    /// The core does not tell, and Soulbeet itself does not either. The music server behind it does.
    func visibility() async throws -> [String: Bool] {
        struct Start: Decodable {
            struct Access: Decodable { let username, subsonicSalt, subsonicToken, apiVersion, clientName: String }
            let navidrome: Access?
        }
        struct Answer: Decodable {
            struct Content: Decodable { let playlists: Playlists? }
            struct Playlists: Decodable { let playlist: [Playlist]? }
            struct Playlist: Decodable {
                let id: String
                let `public`: Bool?
            }
            let content: Content
            enum CodingKeys: String, CodingKey { case content = "subsonic-response" }
        }
        guard let access = try await reader.read(Start.self, "api/client/bootstrap").navidrome else { throw SignInError.noMusicServer }
        let answer = try await reader.read(
            Answer.self, "api/navidrome-proxy/rest/getPlaylists",
            [
                "u": access.username, "s": access.subsonicSalt, "t": access.subsonicToken, "v": access.apiVersion,
                "c": access.clientName, "f": "json",
            ])
        return (answer.content.playlists?.playlist ?? []).reduce(into: [:]) { $0[$1.id] = $1.public ?? false }
    }

    func delete(id: String) async throws {
        _ = try await writer.post(Nothing.self, "api/playlists/delete", ["playlist_id": id])
    }

    func add(songIDs: [String], to id: String) async throws {
        struct Fields: Encodable {
            let playlist_id: String
            let song_ids: [String]
        }
        _ = try await writer.post(SavedPlaylist.self, "api/playlists/add-tracks", Fields(playlist_id: id, song_ids: songIDs))
    }

    func removeEntry(of id: String, expected: [String], at place: Int) async throws {
        struct Fields: Encodable {
            let playlist_id: String
            let expected_song_ids: [String]
            let from: Int
        }
        _ = try await writer.post(
            SavedPlaylist.self, "api/playlists/edit-entry", Fields(playlist_id: id, expected_song_ids: expected, from: place))
    }

    // MARK: Importing

    /// The server looks for every song of the playlist before it answers.
    private static let patience: TimeInterval = 180

    func preview(url: String) async throws -> ImportPreview {
        try await writer.post(ImportPreview.self, "api/playlists/import/preview", ["url": url], patience: Self.patience)
    }

    func commit(_ order: ImportOrder, userID: String?) async throws -> ImportResult {
        struct Fields: Encodable {
            let req: ImportOrder
            let expected_user_id: String?
        }
        return try await writer.post(
            ImportResult.self, "api/playlists/import/commit", Fields(req: order, expected_user_id: userID), patience: Self.patience)
    }

    func retryRefused(batch: String, tracks: [ImportOrder.Song]) async throws -> [ImportOutcome] {
        struct Fields: Encodable {
            struct Request: Encodable {
                let batch_id: String
                let tracks: [ImportOrder.Song]
            }
            let req: Request
        }
        return try await writer.post(
            [ImportOutcome].self, "api/playlists/import/retry-refused", Fields(req: .init(batch_id: batch, tracks: tracks)),
            patience: Self.patience)
    }
}
