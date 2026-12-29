import Foundation

/// Whether the server would delete a song's file.
struct SongCheck: Decodable, Equatable, Sendable {
    struct Listener: Decodable, Equatable, Sendable { let kind: String }

    let canDelete: Bool
    var isPendingDiscovery = false
    var otherListeners: [Listener] = []
    /// By name.
    var ownPlaylists: [String] = []
    /// Someone else hearted it or has it in a playlist.
    var isShared: Bool { otherListeners.contains { ["other_listener_mark", "other_listener_playlist"].contains($0.kind) } }
}

struct AlbumCheck: Decodable, Equatable, Sendable {
    struct Song: Decodable, Equatable, Sendable {
        let songId: String
        let canDelete: Bool
        let protectedByOtherListener: Bool
    }

    let deletableBytes: Int64
    let ownPlaylists: [String]
    let tracks: [Song]
    var deletable: [String] { tracks.filter(\.canDelete).map(\.songId) }
    var isShared: Bool { tracks.contains(where: \.protectedByOtherListener) }
}

struct SongDeleteResult: Decodable, Equatable, Sendable {
    let action: String
}

struct AlbumDeleteResult: Decodable, Equatable, Sendable {
    let deletedSongIds: [String]
}

@MainActor
protocol DeleteAsking {
    func check(song id: String) async throws -> SongCheck
    func check(album id: String) async throws -> AlbumCheck
    /// For good. Never call it before the listener said yes.
    func delete(song id: String) async throws -> SongDeleteResult
    /// With `onlyHide`, every file stays, and the songs lose their hearts and get one star.
    func delete(album id: String, onlyHide: Bool) async throws -> AlbumDeleteResult
}

struct DeleteServer: DeleteAsking {
    let reader: ServerReader
    let writer: ServerWriter

    private struct Request<Fields: Encodable>: Encodable { let req: Fields }

    func check(song id: String) async throws -> SongCheck {
        try await reader.read(SongCheck.self, "api/curation/guard-preview/\(id)")
    }

    func check(album id: String) async throws -> AlbumCheck {
        try await reader.read(AlbumCheck.self, "api/curation/album-guard-preview/\(id)", patience: 60)
    }

    func delete(song id: String) async throws -> SongDeleteResult {
        struct Fields: Encodable {
            let song_id: String
            let confirm_delete = true
        }
        return try await writer.post(SongDeleteResult.self, "api/curation/drop", Request(req: Fields(song_id: id)), patience: 60)
    }

    func delete(album id: String, onlyHide: Bool) async throws -> AlbumDeleteResult {
        struct Fields: Encodable {
            let album_id: String
            let confirm_delete = true
            let protect_only: Bool
        }
        return try await writer.post(
            AlbumDeleteResult.self, "api/curation/drop-album", Request(req: Fields(album_id: id, protect_only: onlyHide)), patience: 120)
    }
}
