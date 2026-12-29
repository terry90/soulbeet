import Foundation

/// The server's tools for a tidy library.
@MainActor
protocol CareAsking {
    func audit(folder: String?) async throws -> CareAudit
    func duplicates(folder: String?) async throws -> DuplicatesReport
    func lowQuality(folder: String?, filter: QualityFilter, from offset: Int, most: Int) async throws -> LowQualityReport
    func findAndAdd(covers: Bool, lyrics: Bool, folder: String?) async throws -> CareRun
    /// Nil when there was none since the server started.
    func run() async throws -> CareRun?
    func stop() async throws -> CareRun?
    /// The server's word for what becomes of it.
    func upgrade(_ song: LowQualitySong) async throws -> String
}

struct CareServer: CareAsking {
    let reader: ServerReader
    let writer: ServerWriter

    /// Songs in each list of a look through the library.
    nonisolated static let listed = 50
    /// Songs the server looks at in one run.
    nonisolated static let runLimit = 100
    /// It says nothing while it reads the files of a large library.
    nonisolated static let scanPatience: TimeInterval = 600

    func audit(folder: String?) async throws -> CareAudit {
        struct Fields: Encodable {
            let folder_id: String?
            let sample_limit: Int
        }
        return try await writer.post(
            CareAudit.self, "api/library-care/audit", Fields(folder_id: folder, sample_limit: Self.listed), patience: Self.scanPatience)
    }

    func duplicates(folder: String?) async throws -> DuplicatesReport {
        try await reader.read(DuplicatesReport.self, "api/library-care/duplicates", ["folder_id": folder], patience: Self.scanPatience)
    }

    func lowQuality(folder: String?, filter: QualityFilter, from offset: Int, most: Int) async throws -> LowQualityReport {
        struct Fields: Encodable {
            struct Query: Encodable {
                let folder_id: String?
                let max_bitrate_kbps, offset, limit: Int
            }
            let query: Query
        }
        let query = Fields.Query(folder_id: folder, max_bitrate_kbps: filter.rawValue, offset: offset, limit: most)
        return try await writer.post(
            LowQualityReport.self, "api/library-care/low-bitrate", Fields(query: query), patience: Self.scanPatience)
    }

    func findAndAdd(covers: Bool, lyrics: Bool, folder: String?) async throws -> CareRun {
        struct Fields: Encodable {
            struct Selection: Encodable {
                let kind = "all_missing_from_audit"
                let folder_id: String?
                let limit = CareServer.runLimit
            }
            struct Request: Encodable {
                let selection: Selection
                let artwork, lyrics: Bool
                let overwrite = false
            }
            let req: Request
        }
        let request = Fields.Request(selection: .init(folder_id: folder), artwork: covers, lyrics: lyrics)
        return try await writer.post(
            CareRun.self, "api/library-care/backfill/start", Fields(req: request), patience: Self.scanPatience)
    }

    func run() async throws -> CareRun? { try await reader.read(CareRun?.self, "api/library-care/backfill/status") }

    func stop() async throws -> CareRun? {
        try await writer.post(CareRun?.self, "api/library-care/backfill/cancel", [String: String]())
    }

    func upgrade(_ song: LowQualitySong) async throws -> String {
        struct Fields: Encodable {
            struct Request: Encodable {
                let navidrome_song_id, artist, title, album: String
                let recording_mbid, folder_id: String?
                let codec: String
                let duration_s: Int?
                let trigger_reason = "manual"
            }
            let req: Request
        }
        struct Answer: Decodable { let outcome: String }
        let request = Fields.Request(
            navidrome_song_id: song.songId, artist: song.artist, title: song.title, album: song.album, recording_mbid: song.recordingMbid,
            folder_id: song.folderId, codec: song.format, duration_s: song.durationSecs)
        return try await writer.post(Answer.self, "api/archival-upgrades/trigger", Fields(req: request)).outcome
    }
}

/// Everything that changes a file can take as long as a scan of the library.
private let changePatience: TimeInterval = 180

extension CareServer {
    @MainActor
    init(_ services: AppServices) {
        self.init(
            reader: ServerReader(session: services.session, connection: services.connection),
            writer: ServerWriter(session: services.session, connection: services.connection))
    }
}

extension CareServer: CareDeleting {
    func previewDelete(_ chosen: [String: String?]) async throws -> DeletePreview {
        struct Fields: Encodable {
            struct Selection: Encodable {
                let song_id: String
                let keep_song_id: String?

                func encode(to encoder: any Encoder) throws {
                    var values = encoder.container(keyedBy: CodingKeys.self)
                    try values.encode(song_id, forKey: .song_id)
                    // The server wants the word null.
                    try values.encode(keep_song_id, forKey: .keep_song_id)
                }
                enum CodingKeys: CodingKey { case song_id, keep_song_id }
            }
            let selections: [Selection]
        }
        let selections = chosen.sorted { $0.key < $1.key }.map { Fields.Selection(song_id: $0.key, keep_song_id: $0.value) }
        return try await writer.post(
            DeletePreview.self, "api/library-care/duplicates/preview-delete", Fields(selections: selections), patience: changePatience)
    }

    func delete(_ confirmation: DeleteConfirmation) async throws -> DeleteResult {
        struct Fields: Encodable {
            struct Confirmation: Encodable {
                let review_id: String
                let song_ids: [String]
            }
            let confirmation: Confirmation
        }
        return try await writer.post(
            DeleteResult.self, "api/library-care/duplicates/execute-delete",
            Fields(confirmation: .init(review_id: confirmation.reviewId, song_ids: confirmation.songIds)), patience: changePatience)
    }
}

extension CareServer: CareReplacing {
    func reviewReplacement(covers: Bool, lyrics: Bool, folder: String?, from offset: Int) async throws -> ReplacementList {
        struct Fields: Encodable {
            struct Request: Encodable {
                let folder_id: String?
                let artwork, lyrics: Bool
                let offset: Int
            }
            let req: Request
        }
        let request = Fields.Request(folder_id: folder, artwork: covers, lyrics: lyrics, offset: offset)
        return try await writer.post(
            ReplacementList.self, "api/library-care/replace/review", Fields(req: request), patience: Self.scanPatience)
    }

    func replace(review: String, files: [String]) async throws -> CareRun {
        struct Fields: Encodable {
            struct Confirmation: Encodable {
                let review_id: String
                let file_ids: [String]
            }
            let confirmation: Confirmation
        }
        return try await writer.post(
            CareRun.self, "api/library-care/replace/start", Fields(confirmation: .init(review_id: review, file_ids: files)),
            patience: changePatience)
    }
}

extension CareServer: CareEditing {
    func inspect(songID: String) async throws -> InspectedSong {
        // The path is put together from its parts, which takes care of special letters.
        try await reader.read(InspectedSong.self, "api/library-care/inspect/\(songID)", patience: changePatience)
    }

    func retag(_ request: RetagRequest) async throws -> RetagAnswer {
        struct Fields: Encodable { let req: RetagRequest }
        return try await writer.post(RetagAnswer.self, "api/library-care/retag", Fields(req: request), patience: changePatience)
    }
}
