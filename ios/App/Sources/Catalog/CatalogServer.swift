import Foundation
import SoulbeetCore

struct SongRequest: Equatable, Sendable {
    var artist: String
    var title: String
    var album: String?
    var recordingID: String?
    /// The edition of the album.
    var releaseID: String?
    var seconds: UInt32?
    /// Those of the row of the catalog, so that a song that waits can still be told apart.
    var catalogKey: String?
    var disc: UInt32?
    var position: UInt32?
    /// Somebody waits to hear it, so the fastest source goes first.
    var plays: Bool
}

enum SongAnswer: Equatable, Sendable {
    case owned(songID: String)
    case started(request: String, batch: String?, job: String?)
}

/// One release of an album, for example a remaster.
struct Edition: Decodable, Identifiable, Equatable, Sendable {
    let id: String
    let title: String
    let year: String?
    let country: String?
    let disambiguation: String?
    let format: String?
    let trackCount: Int
    /// As far as it is known: YYYY, YYYY-MM or YYYY-MM-DD.
    var date: String?
    var barcode: String?
}

/// The server will not download it.
struct DownloadRefused: Error {
    let code: String
    let problem: FfiTransferProblem
}

@MainActor
protocol CatalogAsking {
    /// Never sent a second time by itself: one without an answer may have arrived.
    func ask(for song: SongRequest) async throws -> SongAnswer
    /// Whether the account has a folder for new music.
    func hasFolder() async throws -> Bool
    /// The names are for an album whose group is not known.
    func editions(group: String?, artist: String, title: String) async throws -> [Edition]
}

/// What the core has no functions for.
struct CatalogServer: CatalogAsking {
    let session: SessionService
    let connection: Connection

    func ask(for song: SongRequest) async throws -> SongAnswer {
        struct Fields: Encodable {
            struct Song: Encodable {
                let artist, title: String
                let prefer_fast, play_now: Bool
                let album, recording_mbid, release_mbid: String?
                let duration_s: UInt32?
                let key: String?
                let disc, position: UInt32?
            }
            let req: Song
        }
        struct Answer: Decodable {
            struct Status: Decodable {
                let kind: String
                let navidromeSongId, batchId, jobId: String?
            }
            let requestId: String
            let status: Status
        }
        let fields = Fields(
            req: .init(
                artist: song.artist, title: song.title, prefer_fast: song.plays, play_now: song.plays,
                album: song.album?.unlessBlank, recording_mbid: song.recordingID?.unlessBlank,
                release_mbid: song.releaseID?.unlessBlank, duration_s: song.seconds.flatMap { $0 > 0 ? $0 : nil }, key: song.catalogKey, disc: song.disc,
                position: song.position))
        do {
            let answer = try await post(Answer.self, "api/acquire-and-play", fields)
            if answer.status.kind == "already_owned", let id = answer.status.navidromeSongId?.unlessBlank {
                return .owned(songID: id)
            }
            return .started(
                request: answer.requestId, batch: answer.status.batchId?.unlessBlank, job: answer.status.jobId?.unlessBlank)
        } catch let refusal as ServerRefusal {
            guard let known = downloadRefusal(body: String(decoding: refusal.body, as: UTF8.self)) else {
                throw SignInError.server(refusal.status)
            }
            throw DownloadRefused(code: known.code, problem: known.problem)
        }
    }

    func hasFolder() async throws -> Bool {
        struct Folder: Decodable { let id: String }
        return try await ServerReader(session: session, connection: connection).read(Folder?.self, "api/folder") != nil
    }

    func editions(group: String?, artist: String, title: String) async throws -> [Edition] {
        var album = ["artist": artist, "title": title]
        album["id"] = group?.unlessBlank
        do {
            return try await post([Edition].self, "api/metadata/editions", ["input": album])
        } catch let refusal as ServerRefusal {
            throw SignInError.server(refusal.status)
        }
    }

    private func post<T: Decodable>(_ type: T.Type, _ path: String, _ fields: some Encodable) async throws -> T {
        try await ServerWriter(session: session, connection: connection).post(type, path, fields)
    }
}

extension String {
    var unlessBlank: String? {
        let text = trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }
}
