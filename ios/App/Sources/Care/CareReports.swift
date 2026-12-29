import Foundation

/// A song as Care names it.
struct CareSong: Decodable, Equatable, Hashable, Sendable, Identifiable {
    let songId, title, artist, album: String
    var id: String { songId }
}

/// What a look through the library found. The lists can be shorter than the counts.
struct CareAudit: Decodable, Equatable, Sendable {
    struct Folder: Decodable, Equatable, Sendable {
        let folderId, name: String
    }
    struct Summary: Decodable, Equatable, Sendable {
        var untrackedOnDisk = 0, missingInNavidrome = 0, splitAlbums = 0, missingMbids = 0, missingCoverArt = 0, missingLyrics = 0
        var fileIssues: Int { untrackedOnDisk + missingInNavidrome + splitAlbums }
    }
    struct LooseFile: Decodable, Equatable, Sendable {
        let filename, relativePath, folderId, folderName: String
    }
    struct SplitAlbum: Decodable, Equatable, Sendable {
        let album, artist: String
        let folderNames: [String]
        let trackCount: Int
    }
    let foldersAudited: [Folder]
    let summary: Summary
    let untrackedOnDisk: [LooseFile]
    let missingInNavidrome: [CareSong]
    let splitAlbums: [SplitAlbum]
    let missingMbids: [CareSong]
}

/// The server's search for covers and lyrics. It goes on without the app.
struct CareRun: Decodable, Equatable, Sendable {
    struct Miss: Decodable, Equatable, Sendable {
        let songId, title, artist, album: String
        let artworkStatus, lyricsStatus: String?
    }
    let jobId: String
    var state: String
    let total, processed, artworkWritten, lyricsWritten, errors: Int
    // An older server leaves these out.
    let artwork, lyrics, replacing, stopping: Bool?
    let artworkNotFound, lyricsNotFound, waiting, keptChanged, keptBetter: Int?
    let missed: [Miss]?

    var isOver: Bool { ["completed", "cancelled", "failed"].contains(state) }
}

struct LowQualitySong: Decodable, Equatable, Sendable, Identifiable {
    let songId, title, artist, album, format: String
    let bitrateKbps: Int
    let durationSecs: Int?
    let folderId, recordingMbid: String?
    let hasMusicbrainzMatch, isOwnFolder, archivalEligible: Bool
    let activeUpgradeStatus: String?
    var id: String { songId }
}

struct LowQualityReport: Decodable, Equatable, Sendable {
    let total: Int
    let items: [LowQualitySong]
}

struct DuplicateCopy: Decodable, Equatable, Sendable, Identifiable {
    let songId, title, artist, album: String
    let format: String?
    let bitrateKbps: Int?
    let fileSizeBytes: Int64?
    let starred: Bool
    let rating, playCount: Int
    let isLossless, isOwnFolder: Bool
    let folderLabel: String?
    var folderId: String? = nil
    var id: String { songId }
}

struct DuplicateGroup: Decodable, Equatable, Sendable, Identifiable {
    let groupKey, artist, title: String
    /// Nil: nobody knows.
    let sameRecording: Bool?
    let recommendedKeepSongId: String?
    let copies: [DuplicateCopy]
    var id: String { groupKey }
}

struct DuplicatesReport: Decodable, Equatable, Sendable {
    let totalGroups: Int
    let groups: [DuplicateGroup]
}

/// Which low quality songs are listed.
enum QualityFilter: Int, CaseIterable, Sendable {
    case under256 = 256, under192 = 192, allLossy = 320

    var title: String { self == .allLossy ? "All Lossy" : "Under \(rawValue) kbps" }
}
