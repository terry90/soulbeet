import Foundation
import Observation

/// Later servers can know more states than this app.
protocol ServerState: RawRepresentable<String>, Decodable, Sendable {
    static var other: Self { get }
}

extension ServerState {
    init(from decoder: any Decoder) throws {
        self = Self(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .other
    }
}

/// Of a path on the server, only the last name. The rest is nobody's business on a phone.
struct FolderName: Decodable, Sendable {
    let name: String
    private let path: String

    init(from decoder: any Decoder) throws {
        path = try decoder.singleValueContainer().decode(String.self)
        name = path.split(separator: "/").last.map(String.init) ?? "Folder"
    }

    /// Where a file is, from this folder on.
    func inside(_ file: String) -> String {
        let start = path.hasSuffix("/") ? path : path + "/"
        return file.hasPrefix(start) ? String(file.dropFirst(start.count)) : file.split(separator: "/").last.map(String.init) ?? file
    }
}

struct LibraryImport: Decodable, Identifiable, Sendable {
    enum Status: String, ServerState { case queued, running, paused, completed, cancelled, failed, other }

    let id: String
    let sourcePath: FolderName
    let mode: ImportMode
    let status: Status
    let totalUnits, completedUnits, importedUnits, needsDecisionUnits, skippedUnits, failedUnits, alreadyIndexedFiles: Int
    let totalFiles: Int
    let createdAt: String
    /// Why all of it stopped, in the words of the server.
    let error: String?

    var needsListener: Int { failedUnits + needsDecisionUnits }
}

/// One song of an imported playlist.
struct PlaylistImport: Decodable, Identifiable, Sendable {
    enum State: String, ServerState {
        case queued, searching, downloading, importing, indexing, failed, done, cancelled, dismissed, other
        case needsSource = "needs_source_choice"
        case needsMatch = "needs_decision"
    }

    /// A source that can be chosen.
    struct Candidate: Decodable, Hashable, Sendable {
        let candidateIndex: Int
        let label, quality: String
    }

    let jobId, artist, title: String
    let state: State
    let failure: ServerFailure?
    let candidates: [Candidate]?
    var id: String { jobId }
}

/// A song that the server replaces with a lossless copy.
struct Upgrade: Decodable, Identifiable, Sendable {
    enum Status: String, ServerState {
        case queued, searching, downloading, completed, failed, other
        case alreadyLossless = "skipped_already_lossless"
    }

    let id, artist, title, originalCodec, triggerReason: String
    let status: Status
}

struct Share: Decodable, Identifiable, Sendable {
    let id, senderUserId, senderUsername, recipientUsername, artist, album, title, createdAt: String
}

struct Deletion: Decodable, Identifiable, Sendable {
    enum Reason: String, ServerState { case disliked, replaced, cleanup, other }

    let id, title, artist, createdAt: String
    let reason: Reason
    /// The connected app that did it.
    let client: String?
}

enum ShareDirection: String, CaseIterable {
    case all, incoming, outgoing

    var title: String {
        switch self {
        case .all: "All"
        case .incoming: "Received"
        case .outgoing: "Sent"
        }
    }
}

/// A list from the server. After a failure, the old rows stay.
struct ServerRows<Row: Sendable>: Sendable {
    var rows: [Row]?
    var failure: String?

    mutating func take(_ answer: Result<[Row], any Error>) {
        switch answer {
        case .success(let rows): self = Self(rows: rows)
        case .failure(let error): if !isCancelled(error) { failure = plainText(error) }
        }
    }
}

/// The page was left.
private func isCancelled(_ error: any Error) -> Bool {
    error is CancellationError || (error as? URLError)?.code == .cancelled
}

/// Imports, upgrades and history of the server, to look at.
@MainActor
@Observable
final class ServerActivity {
    private(set) var imports = ServerRows<LibraryImport>()
    private(set) var playlistImports = ServerRows<PlaylistImport>()
    private(set) var upgrades = ServerRows<Upgrade>()
    private(set) var shares = ServerRows<Share>()
    private(set) var deletions = ServerRows<Deletion>()
    private(set) var direction = ShareDirection.all
    private(set) var isLoadingMore = false
    var hasMoreShares: Bool { nextShares != nil }

    private var nextShares: String?
    /// Another account, or another direction: answers from before no longer count.
    @ObservationIgnored private var account = 0
    @ObservationIgnored private var question = 0

    private struct SharePage: Decodable {
        let entries: [Share]
        let nextCursor: String?
    }

    private static let sharesPerPage = 50
    private let reader: ServerReader

    init(reader: ServerReader) { self.reader = reader }

    func load(_ section: ActivitySection) async {
        let account = account
        switch section {
        case .downloads, .transfers: break
        case .imports:
            async let folders = read(LibraryImport.self, "api/library-import/batches")
            async let playlists = read(PlaylistImport.self, "api/playlists/import/jobs")
            let answers = await (folders, playlists)
            guard account == self.account else { return }
            imports.take(answers.0)
            playlistImports.take(answers.1)
        case .upgrades:
            let answer = await read(Upgrade.self, "api/archival-upgrades")
            if account == self.account { upgrades.take(answer) }
        case .history:
            async let shares: Void = loadShares()
            async let deleted = read(Deletion.self, "api/navidrome/deletion-history")
            let answer = await (deleted, shares).0
            if account == self.account { deletions.take(answer) }
        }
    }

    /// Whether the server works on something in this list, so that it changes by itself.
    func isWorking(_ section: ActivitySection) -> Bool {
        switch section {
        case .imports:
            imports.rows?.contains { [.queued, .running].contains($0.status) } == true
                || playlistImports.rows?.contains { playlistWork.contains($0.state) } == true
        case .upgrades: upgrades.rows?.contains { [.queued, .searching, .downloading].contains($0.status) } == true
        case .downloads, .transfers, .history: false
        }
    }

    /// What needs its listener comes first. What was taken off the list is not on it.
    var playlistSongs: [PlaylistImport]? {
        playlistImports.rows.map { rows in
            let groups: [[PlaylistImport.State]] = [[.needsSource, .needsMatch], [.failed], playlistWork + [.other], [.done], [.cancelled]]
            return groups.flatMap { states in rows.filter { states.contains($0.state) } }
        }
    }

    /// How many songs of playlists are over.
    var playlistHistory: Int { playlistImports.rows?.count { [.done, .cancelled].contains($0.state) } ?? 0 }

    private var playlistWork: [PlaylistImport.State] { [.queued, .searching, .downloading, .importing, .indexing] }

    func show(_ direction: ShareDirection) async {
        guard direction != self.direction else { return }
        self.direction = direction
        shares = ServerRows()
        nextShares = nil
        await loadShares()
    }

    func loadMoreShares() async {
        guard let nextShares, !isLoadingMore else { return }
        isLoadingMore = true
        await loadShares(from: nextShares)
        isLoadingMore = false
    }

    private func loadShares(from start: String? = nil) async {
        question += 1
        let question = question
        do {
            let page = try await reader.read(
                SharePage.self, "api/shares/history",
                ["direction": direction.rawValue, "limit": "\(Self.sharesPerPage)", "offset": start])
            guard question == self.question else { return }
            let old = start == nil ? [] : shares.rows ?? []
            let known = Set(old.map(\.id))
            shares = ServerRows(rows: old + page.entries.filter { !known.contains($0.id) })
            nextShares = page.nextCursor
        } catch {
            if question == self.question, !isCancelled(error) { shares.failure = plainText(error) }
        }
    }

    private func read<Row: Decodable & Sendable>(_ row: Row.Type, _ path: String) async -> Result<[Row], any Error> {
        do { return .success(try await reader.read([Row].self, path)) } catch { return .failure(error) }
    }

    func close() {
        account += 1
        question += 1
        imports = ServerRows()
        playlistImports = ServerRows()
        upgrades = ServerRows()
        shares = ServerRows()
        deletions = ServerRows()
        nextShares = nil
        direction = .all
    }
}

// MARK: In Soulbeet's words

func importText(_ item: LibraryImport) -> String {
    let progress = "\(item.completedUnits) of \(item.totalUnits)"
    return switch item.status {
    case .queued: "Queued"
    case .running: item.totalUnits > 0 ? "Running · \(progress)" : "Running"
    case .paused: "Paused · \(progress)"
    case .completed: "Completed"
    case .cancelled: "Cancelled"
    case .failed: "Failed"
    case .other: ""
    }
}

func importCounts(_ item: LibraryImport) -> String {
    let open = item.needsDecisionUnits
    let files = item.alreadyIndexedFiles
    return [
        item.importedUnits > 0 ? "\(item.importedUnits) imported" : nil,
        open > 0 ? "\(open) \(open == 1 ? "needs" : "need") attention" : nil,
        item.skippedUnits > 0 ? "\(item.skippedUnits) skipped" : nil,
        item.failedUnits > 0 ? "\(item.failedUnits) failed" : nil,
        files > 0 ? "\(files) \(files == 1 ? "file" : "files") already in your library" : nil,
    ]
    .compactMap(\.self).joined(separator: " · ")
}

func playlistImportText(_ song: PlaylistImport) -> String {
    let state = playlistImportText(song.state)
    return song.state == .failed ? "\(state) · \(problemText(song.failure?.problem ?? .downloadFailed))" : state
}

func playlistImportText(_ state: PlaylistImport.State) -> String {
    switch state {
    case .queued: "Queued"
    case .searching: "Searching"
    case .downloading: "Downloading"
    case .importing: "Importing…"
    case .indexing: "Organizing"
    case .needsSource: "Needs a source"
    case .needsMatch: "Needs a match"
    case .failed: "Failed"
    case .done: "Completed"
    case .cancelled: "Cancelled"
    case .dismissed: "Dismissed"
    case .other: ""
    }
}

func upgradeText(_ status: Upgrade.Status) -> String {
    switch status {
    case .queued: "Queued"
    case .searching: "Searching"
    case .downloading: "Downloading"
    case .completed: "Completed"
    case .alreadyLossless: "Already lossless"
    case .failed: "Failed"
    case .other: ""
    }
}

func upgradeDetail(_ item: Upgrade) -> String {
    let reason: String? =
        switch item.triggerReason {
        case "keep", "kept": "Kept"
        case "star", "starred": "Favorite"
        case "promote", "promoted": "Promoted"
        case "auto_upgrade": "Auto-upgrade"
        case "manual": "Manual retry"
        default: nil
        }
    return [item.artist, "\(item.originalCodec.uppercased()) to FLAC", reason].compactMap(\.self).joined(separator: " · ")
}

func shareText(_ item: Share, userID: String) -> String {
    item.senderUserId == userID ? "To \(item.recipientUsername)" : "From \(item.senderUsername)"
}

func deletionText(_ item: Deletion) -> String {
    let what = item.reason == .replaced ? "Replaced" : "Deleted"
    return item.client.map { "\(what) via \($0)" } ?? what
}
