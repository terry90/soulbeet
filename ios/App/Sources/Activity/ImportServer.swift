import Foundation
import SoulbeetCore

/// Why something failed on the server.
struct ServerFailure: Codable, Sendable {
    /// `message` is in the words of the server. It can hold paths, so only pages about one failure show it.
    let code, stage, message, retry: String

    /// The core knows the problem by the server's code, but only reads it from a refusal.
    var problem: FfiTransferProblem? {
        guard let body = try? JSONEncoder().encode(["data": ["ServerError": ["details": self]]]) else { return nil }
        return downloadRefusal(body: String(decoding: body, as: UTF8.self))?.problem
    }
}

/// How an import treats the files.
enum ImportMode: String, ServerState, Encodable {
    case registerAsIs = "register_as_is"
    case tagInPlace = "tag_in_place"
    case enrichInPlace = "enrich_in_place"
    case tagAndOrganize = "tag_and_organize"
    case other

    static let all: [Self] = [.registerAsIs, .tagInPlace, .enrichInPlace, .tagAndOrganize]

    var title: String {
        switch self {
        case .registerAsIs: "Leave Files Untouched"
        case .tagInPlace: "Tag in Place"
        case .enrichInPlace: "Re-Tag & Enrich Existing Library"
        case .tagAndOrganize: "Tag & Organize"
        case .other: ""
        }
    }

    var text: String {
        switch self {
        case .registerAsIs: "Adds songs without changing their tags, names or folders."
        case .tagInPlace: "Updates the tags of new files without moving them. Keeps play counts and ratings."
        case .enrichInPlace: "Fills in missing genres, artwork, lyrics and volume leveling across your library, without moving files."
        case .tagAndOrganize: "Updates the tags and sorts files into Artist / Album / Track folders."
        case .other: ""
        }
    }
}

enum ImportControl: String { case pause, resume, cancel }

/// A song or an album folder of an import that needs its listener.
struct ImportSong: Decodable, Identifiable, Sendable {
    enum Status: String, ServerState {
        case failed, other
        case needsMatch = "needs_decision"
    }

    let id, sourcePath, displayName: String
    let isAlbumDir: Bool
    let fileCount: Int
    let status: Status
    let skipKind: String?
    let failure: ServerFailure?
}

/// What a folder on the server would bring in.
struct ImportScan: Decodable, Sendable {
    let inPlace: Bool
    let totalUnits, albumUnits, singletonUnits, totalFiles, alreadyIndexedFiles: Int
    let enrichTotalUnits, enrichAlbumUnits, enrichSingletonUnits, enrichTotalFiles: Int?
}

/// The server's part in imports.
struct ImportServer {
    let reader: ServerReader
    let writer: ServerWriter

    static let mostSongs = 100

    private struct Answer: Decodable {
        // Only that it is one. The list is read again anyway.
        init(from decoder: any Decoder) throws {}
    }

    private struct Job: Encodable { let job_id: String }

    // MARK: Songs of playlists

    @MainActor
    func retry(job: String) async throws { _ = try await writer.post(Answer.self, "api/playlists/import/jobs/retry", Job(job_id: job)) }

    @MainActor
    func dismiss(job: String) async throws { _ = try await writer.post(Answer.self, "api/playlists/import/jobs/dismiss", Job(job_id: job)) }

    /// Without a source, the song is left out.
    @MainActor
    func choose(source: Int?, job: String) async throws {
        struct Fields: Encodable {
            let job_id: String
            let candidate_index: Int?
            func encode(to encoder: any Encoder) throws {
                var fields = encoder.container(keyedBy: CodingKeys.self)
                try fields.encode(job_id, forKey: .job_id)
                try fields.encode(candidate_index, forKey: .candidate_index)
            }
            enum CodingKeys: CodingKey { case job_id, candidate_index }
        }
        _ = try await writer.post(Answer.self, "api/playlists/import/jobs/resolve", Fields(job_id: job, candidate_index: source))
    }

    @MainActor
    func clearFinished() async throws {
        _ = try await writer.post(Answer.self, "api/playlists/import/jobs/clear-finished", [String: String]())
    }

    // MARK: Files on the server

    @MainActor
    func songs(of batch: String) async throws -> [ImportSong] {
        struct Detail: Decodable { let items: [ImportSong] }
        func read(_ status: ImportSong.Status) async throws -> [ImportSong] {
            try await reader.read(
                Detail.self, "api/library-import/batches/\(batch)", ["status": status.rawValue, "limit": "\(Self.mostSongs)"]
            ).items
        }
        let failed = try await read(.failed)
        let known = Set(failed.map(\.id))
        return failed + (try await read(.needsMatch)).filter { !known.contains($0.id) }
    }

    @MainActor
    func control(_ batch: String, _ control: ImportControl) async throws {
        _ = try await writer.post(Answer.self, "api/library-import/batches/\(batch)/\(control.rawValue)", [String: String]())
    }

    @MainActor
    func take(_ step: ImportStep, song: String) async throws {
        let path = "api/library-import/items/\(song)/resolve"
        switch step {
        case .tryAgain: _ = try await writer.post(Answer.self, path, ["action": ["Choose": "Auto"]])
        case .currentTags: _ = try await writer.post(Answer.self, path, ["action": ["Choose": "AsIs"]])
        case .remove: _ = try await writer.post(Answer.self, path, ["action": "Dismiss"])
        }
    }

    // MARK: A new one

    private struct Folder: Encodable {
        /// Nil is the library itself.
        let source: String?
        var mode: ImportMode?
        let user: String?

        func encode(to encoder: any Encoder) throws {
            var fields = encoder.container(keyedBy: CodingKeys.self)
            try fields.encode(source, forKey: .source)
            try fields.encodeIfPresent(mode, forKey: .mode)
            try fields.encode(user, forKey: .user)
        }
        enum CodingKeys: String, CodingKey {
            case source = "source_path"
            case mode
            case user = "expected_user_id"
        }
    }

    /// Only looks. A large folder takes a while.
    @MainActor
    func scan(_ folder: String?, userID: String?) async throws -> ImportScan {
        try await writer.post(ImportScan.self, "api/library-import/scan", Folder(source: folder, user: userID), patience: 300)
    }

    @MainActor
    func start(_ folder: String?, _ mode: ImportMode, userID: String?) async throws {
        _ = try await writer.post(
            LibraryImport.self, "api/library-import/start", Folder(source: folder, mode: mode, user: userID), patience: 300)
    }
}
