import Foundation
import Observation
import SoulbeetCore

/// A song's details as they stand in its file.
struct InspectedSong: Decodable, Equatable, Sendable {
    let songId, title, artist, album: String
    let albumId, albumArtist, genre, format, folderName: String?
    let year, trackNumber, discNumber: UInt32?
    let bitrateKbps: Int?
    let hasMusicbrainzMatch, isOwnFolder, isPendingDiscovery, canRelocate, visibleToOtherUsers: Bool
}

enum SongField: CaseIterable {
    case title, artist, album, albumArtist, genre, year, track, disc

    var name: String {
        switch self {
        case .title: "Title"
        case .artist: "Artist"
        case .album: "Album"
        case .albumArtist: "Album Artist"
        case .genre: "Genre"
        case .year: "Year"
        case .track: "Track Number"
        case .disc: "Disc Number"
        }
    }
    var isNumber: Bool { [.year, .track, .disc].contains(self) }

    func value(of song: InspectedSong) -> String {
        switch self {
        case .title: song.title
        case .artist: song.artist
        case .album: song.album
        case .albumArtist: song.albumArtist ?? ""
        case .genre: song.genre ?? ""
        case .year: song.year.map(String.init) ?? ""
        case .track: song.trackNumber.map(String.init) ?? ""
        case .disc: song.discNumber.map(String.init) ?? ""
        }
    }
}

struct RetagRequest: Encodable, Sendable {
    struct Mode: Encodable, Sendable {
        struct Candidate: Encodable, Sendable { let data_source, id: String }
        let kind: String
        // Of a change by hand. What is left out stays.
        var title, artist, album, album_artist, genre: String?
        var year, track_number, disc_number: UInt32?
        // Of a match.
        var album_mode: Bool?
        var candidate: Candidate?
    }
    let song_id: String
    var album_id: String?
    let mode: Mode
    /// Only looks, and writes nothing.
    let dry_run: Bool
    let relocate: Bool
}

struct RetagAnswer: Decodable, Sendable {
    struct Entry: Decodable, Sendable {
        struct Choices: Decodable, Sendable { let candidates: [SongMatch] }
        let status: String
        let error: String?
        let candidates: Choices?
        var isWrong: Bool { error != nil || status == "error" }
    }
    let entries: [Entry]
}

struct SongMatch: Decodable, Equatable, Sendable {
    struct Fit: Decodable, Equatable, Sendable { let matched, total, extraFiles: UInt32 }
    let dataSource, id, artist, title: String
    let album, country, disambig: String?
    let year, lengthSecs: UInt32?
    let perMille: Int
    let tracks: Fit?

    /// Nil when it is not close.
    var closeness: String? { perMille >= 960 ? "Exact match" : perMille >= 850 ? "Close match" : nil }

    /// The same words as for the match of a download.
    var facts: [String] {
        let match = FfiMatchCandidate(
            dataSource: dataSource, id: id, artist: artist, title: title, album: album, year: year, country: country, disambig: disambig,
            difference: nil, lengthSecs: lengthSecs,
            tracks: tracks.map { FfiTrackFit(matched: $0.matched, total: $0.total, extraFiles: $0.extraFiles) })
        return matchFacts(match, tracks == nil ? .track : .album)
    }
}

@MainActor
protocol CareEditing {
    func inspect(songID: String) async throws -> InspectedSong
    func retag(_ request: RetagRequest) async throws -> RetagAnswer
}

/// Changes the details of a song in its file on the server, by hand or from a match.
@MainActor
@Observable
final class SongDetails {
    enum Tab: Hashable { case edit, match }

    private(set) var song: InspectedSong?
    var tab = Tab.edit { didSet { if tab != oldValue { problem = nil } } }
    var fields: [SongField: String] = [:]
    var isWholeAlbum = false { didSet { if isWholeAlbum != oldValue { (matches, picked) = (nil, nil) } } }
    var organizesFiles = false
    /// Nil until they were looked for.
    private(set) var matches: [SongMatch]?
    var picked: SongMatch?
    private(set) var problem: String?
    private(set) var isLoading = false
    private(set) var isFinding = false
    private(set) var isSaving = false
    private(set) var hasSaved = false
    private(set) var savedText = "Details saved."
    private let songID: String
    private let server: any CareEditing
    private let onSaved: () -> Void

    init(songID: String, server: any CareEditing, onSaved: @escaping () -> Void) {
        self.songID = songID
        self.server = server
        self.onSaved = onSaved
    }

    var isBusy: Bool { isLoading || isFinding || isSaving }
    var canEdit: Bool { song != nil && whyReadOnly == nil }
    var whyReadOnly: String? {
        guard let song else { return nil }
        if song.isPendingDiscovery { return "Keep this song in your library before changing its details." }
        return song.isOwnFolder ? nil : "This song is in someone else’s folder, so its details can’t be changed here."
    }

    func load() async {
        guard !isBusy else { return }
        problem = nil
        await read()
        if song?.hasMusicbrainzMatch == false { tab = .match }
    }

    private func read() async {
        isLoading = true
        defer { isLoading = false }
        do {
            let found = try await server.inspect(songID: songID)
            song = found
            fields = Dictionary(uniqueKeysWithValues: SongField.allCases.map { ($0, $0.value(of: found)) })
        } catch {
            problem = careText(error)
        }
    }

    // MARK: By hand

    /// Only what is different. The server cannot empty a field, so an empty one stays as it was.
    private var changes: [SongField: String] {
        guard let song else { return [:] }
        return fields.compactMapValues(\.unlessBlank).filter { $0.value != $0.key.value(of: song) }
    }
    var hasChanges: Bool { !changes.isEmpty }
    /// Says which number is none.
    var wrongNumber: String? {
        let wrong = SongField.allCases.first { field in field.isNumber && changes[field].map { UInt32($0) == nil } == true }
        return switch wrong {
        case .year: "Year must be a whole number, such as 1997."
        case let field?: "\(field == .track ? "Track" : "Disc") number must be a whole number."
        case nil: nil
        }
    }

    /// Call only after the user has confirmed it.
    func save() async {
        guard canEdit, hasChanges, wrongNumber == nil else { return }
        let changes = changes
        let mode = RetagRequest.Mode(
            kind: "direct", title: changes[.title], artist: changes[.artist], album: changes[.album], album_artist: changes[.albumArtist],
            genre: changes[.genre], year: changes[.year].flatMap { UInt32($0) }, track_number: changes[.track].flatMap { UInt32($0) },
            disc_number: changes[.disc].flatMap { UInt32($0) })
        await write(RetagRequest(song_id: songID, mode: mode, dry_run: false, relocate: relocates))
    }

    // MARK: From a match

    private var relocates: Bool { organizesFiles && song?.canRelocate == true }
    private func rematch(_ match: SongMatch?) -> RetagRequest {
        let mode = RetagRequest.Mode(
            kind: "rematch", album_mode: isWholeAlbum, candidate: match.map { .init(data_source: $0.dataSource, id: $0.id) })
        return RetagRequest(
            song_id: songID, album_id: isWholeAlbum ? song?.albumId : nil, mode: mode, dry_run: match == nil, relocate: match != nil && relocates)
    }

    /// Changes nothing.
    func findMatches() async {
        guard canEdit, !isBusy else { return }
        isFinding = true
        defer { isFinding = false }
        (problem, matches, picked) = (nil, nil, nil)
        do {
            let answer = try await server.retag(rematch(nil))
            // Of an album, every song names the same ones.
            matches = answer.entries.lazy.compactMap { $0.candidates?.candidates }.first { !$0.isEmpty } ?? []
        } catch {
            problem = careText(error)
        }
    }

    /// Call only after the user has confirmed it.
    func apply() async {
        guard canEdit, let picked else { return }
        await write(rematch(picked))
    }

    private func write(_ request: RetagRequest) async {
        guard !isBusy else { return }
        isSaving = true
        defer { isSaving = false }
        problem = nil
        do {
            let answer = try await server.retag(request)
            guard answer.entries.contains(where: { !$0.isWrong }) else {
                problem = "The song could not be changed. It may be in use by a download, or its file can’t be written."
                return
            }
            let failed = answer.entries.count(where: \.isWrong)
            if failed > 0 { savedText = "Details saved, but \(many(failed, "song")) could not be changed." }
            hasSaved = true
            onSaved()
        } catch {
            guard fate(of: error) == .unknown else { return problem = careText(error) }
            await read()
            problem = problem ?? "Could not tell whether it was saved. These are the details the server has now."
            onSaved()
        }
    }
}
