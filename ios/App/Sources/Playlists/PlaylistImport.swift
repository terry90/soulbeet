import Foundation

/// The songs behind a link, before anything is changed.
struct ImportPreview: Decodable, Equatable, Sendable {
    let platform: String
    let title: String
    let truncatedNote: String?
    let tracks: [ImportTrack]

    /// Nil for one that this version does not know.
    var service: String? {
        switch platform {
        case "spotify": "Spotify"
        case "you_tube_music": "YouTube Music"
        case "deezer": "Deezer"
        case "listen_brainz": "ListenBrainz"
        case "music_brainz": "MusicBrainz"
        default: nil
        }
    }
}

struct ImportTrack: Decodable, Equatable, Sendable {
    enum Match: Equatable { case owned, similar(String?), missing, unchecked }

    let index: Int
    let artist, title: String
    let album: String?
    let durationS: UInt32?
    let recordingMbid: String?
    let matchStatus: String
    let matchedLabel: String?
    let lookupFailed: Bool?

    var match: Match {
        // Without an answer of the library, "missing" is only a guess.
        if lookupFailed == true { return .unchecked }
        return switch matchStatus {
        case "in_library": .owned
        case "fuzzy": .similar(matchedLabel?.unlessBlank)
        default: .missing
        }
    }
}

/// What is sent to start an import. Sent again unchanged, the server answers with the first one.
struct ImportOrder: Encodable, Equatable, Sendable {
    struct Target: Encodable, Equatable, Sendable {
        var kind = "create"
        let name: String
        var allow_duplicate_name = false
    }
    struct Song: Encodable, Equatable, Sendable {
        /// Only when it is tried again: where it was in the first order.
        var position: Int?
        let artist, title: String
        let album: String?
        let duration_s: UInt32?
        let recording_mbid: String?

        init(_ track: ImportTrack, position: Int? = nil) {
            self.position = position
            (artist, title, album, duration_s) = (track.artist, track.title, track.album, track.durationS)
            recording_mbid = track.recordingMbid
        }
    }
    let target: Target
    let tracks: [Song]
    let request_id: String
}

struct ImportOutcome: Decodable, Equatable, Sendable {
    let position: Int
    let status: String
    let reason: String?
    let canRetry: Bool?
}

struct ImportResult: Decodable, Equatable, Sendable {
    let batchId: String?
    let playlistId, playlistName: String
    var alreadyInLibrary, queuedForDownload, alreadyRunning, refused: Int
    var outcomes: [ImportOutcome]?
}
