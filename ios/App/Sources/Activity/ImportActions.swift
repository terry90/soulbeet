import Foundation
import Observation
import SoulbeetCore

/// What can be done with a song of an import.
enum ImportStep { case tryAgain, currentTags, remove }

/// Starts imports on the server and deals with the songs that need their listener.
@MainActor
@Observable
final class ImportActions {
    /// What the server is asked about, by the id of the song or the import.
    private(set) var busy: Set<String> = []
    /// Why it refused, by the same ids.
    private(set) var failures: [String: String] = [:]
    /// Songs that need something, by the id of their import.
    private(set) var songs: [String: ServerRows<ImportSong>] = [:]
    static let history = "history"

    @ObservationIgnored private let server: ImportServer
    @ObservationIgnored private let activity: ServerActivity
    @ObservationIgnored private var account = 0

    init(server: ImportServer, activity: ServerActivity) {
        self.server = server
        self.activity = activity
    }

    func tryAgain(_ song: PlaylistImport) async { await ask(song.id) { try await $0.retry(job: song.id) } }
    func remove(_ song: PlaylistImport) async { await ask(song.id) { try await $0.dismiss(job: song.id) } }
    /// Without a source, the song is left out.
    func choose(_ source: PlaylistImport.Candidate?, for song: PlaylistImport) async {
        await ask(song.id) { try await $0.choose(source: source?.candidateIndex, job: song.id) }
    }
    func clearHistory() async { await ask(Self.history) { try await $0.clearFinished() } }

    func control(_ item: LibraryImport, _ control: ImportControl) async {
        await ask(item.id) { try await $0.control(item.id, control) }
    }

    func take(_ step: ImportStep, for song: ImportSong, of item: LibraryImport) async {
        await ask(song.id) { try await $0.take(step, song: song.id) } after: { await self.loadSongs(of: item) }
    }

    func loadSongs(of item: LibraryImport) async {
        let account = account
        let answer: Result<[ImportSong], any Error>
        do { answer = .success(try await server.songs(of: item.id)) } catch { answer = .failure(error) }
        if account == self.account { songs[item.id, default: ServerRows()].take(answer) }
    }

    func newImport(userID: String?) -> NewImport {
        NewImport(server: server, userID: userID) { [activity] in await activity.load(.imports) }
    }

    private func ask(_ id: String, _ work: (ImportServer) async throws -> Void, after: () async -> Void = {}) async {
        guard busy.insert(id).inserted else { return }
        let account = account
        failures[id] = nil
        var failure: String?
        do { try await work(server) } catch { failure = importProblem(error) }
        guard account == self.account else { return }
        // Also after a failure: the server may have done it, or another device.
        await activity.load(.imports)
        await after()
        guard account == self.account else { return }
        failures[id] = failure
        busy.remove(id)
    }

    func close() {
        account += 1
        busy = []
        failures = [:]
        songs = [:]
    }
}

/// An import of files that are already on the server, before it starts.
@MainActor
@Observable
final class NewImport {
    var usesOtherFolder = false
    var path = ""
    private(set) var problem: String?
    private(set) var isScanning = false
    private(set) var isStarting = false
    private var found: (folder: String?, scan: ImportScan)?
    private var chosen = ImportMode.registerAsIs

    @ObservationIgnored private let server: ImportServer
    @ObservationIgnored private let userID: String?
    @ObservationIgnored private let onStart: () async -> Void

    init(server: ImportServer, userID: String?, onStart: @escaping () async -> Void) {
        self.server = server
        self.userID = userID
        self.onStart = onStart
    }

    private var folder: String? { usesOtherFolder ? path.unlessBlank?.trimmingCharacters(in: .whitespacesAndNewlines) : nil }

    /// Of the folder that is chosen now. Nil until it was looked through.
    var scan: ImportScan? {
        guard let found, !isScanning, canScan || isStarting, found.folder == folder else { return nil }
        return found.scan
    }

    var isBusy: Bool { isScanning || isStarting }
    var canScan: Bool { !isBusy && (!usesOtherFolder || folder != nil) }
    var isFromOutside: Bool { scan?.inPlace == false }
    /// Moving files in the library can cost their play counts.
    var movesFiles: Bool { mode == .tagAndOrganize && scan?.inPlace == true }

    /// From outside the library, files are always copied into it.
    var mode: ImportMode {
        get { isFromOutside ? .tagAndOrganize : chosen }
        set { chosen = newValue }
    }

    private var units: Int { (mode == .enrichInPlace ? scan?.enrichTotalUnits : scan?.totalUnits) ?? 0 }
    var canStart: Bool { !isBusy && units > 0 }

    func isRecommended(_ mode: ImportMode) -> Bool {
        guard let scan else { return false }
        if !scan.inPlace { return mode == .tagAndOrganize }
        return mode == (scan.totalUnits == 0 && (scan.enrichTotalUnits ?? 0) > 0 ? .enrichInPlace : .registerAsIs)
    }

    var summary: String? {
        guard let scan else { return nil }
        func counted(_ count: Int, _ one: String) -> String { "\(count) \(one)\(count == 1 ? "" : "s")" }
        let known = scan.alreadyIndexedFiles
        if mode == .enrichInPlace {
            let what = "\(counted(scan.enrichAlbumUnits ?? 0, "album")) and \(counted(scan.enrichSingletonUnits ?? 0, "loose track"))"
            return "Will enrich \(what) (\(counted(scan.enrichTotalFiles ?? 0, "file"))) in place" + (known > 0 ? ", including \(known) already indexed" : "")
        }
        if scan.totalUnits == 0 {
            return known > 0
                ? "Everything is already in your library (\(counted(known, "file")))."
                : "No audio files found. Add some to this folder, or choose another one."
        }
        let what = "\(counted(scan.albumUnits, "unindexed album")) and \(counted(scan.singletonUnits, "loose track"))"
        return "Found \(what) (\(counted(scan.totalFiles, "file"))), \(known) already indexed"
    }

    func look() async { if scan == nil { await scan() } }

    func scan() async {
        guard canScan else { return }
        let folder = folder
        isScanning = true
        problem = nil
        found = nil
        do { found = (folder, try await server.scan(folder, userID: userID)) } catch { problem = importProblem(error) }
        isScanning = false
    }

    /// Whether it started.
    func start() async -> Bool {
        guard canStart, let found else { return false }
        let mode = mode
        isStarting = true
        problem = nil
        defer { isStarting = false }
        do {
            try await server.start(found.folder, mode, userID: userID)
            await onStart()
            return true
        } catch {
            problem =
                fate(of: error) == .unknown ? "No answer. The import may have started, so look at the list first." : importProblem(error)
            await onStart()
            return false
        }
    }
}

// MARK: In Soulbeet's words

func importProblem(_ error: any Error) -> String {
    switch (error as? ServerRefusal)?.code {
    case "already_running": "Another import is still running."
    case "folder_required": "Your account has no library folder yet. Set it on the Soulbeet website, in Settings under My Library."
    case "permission_not_granted": "The server does not allow importing from this folder."
    case "invalid_input": "The server cannot use this folder. Check that it exists and is written in full."
    case "wrong_job_state", "unknown_handle": "This changed in the meantime. Look at the list again."
    case "import_files_gone": "The files are no longer there."
    case "source_file_changed": "The files changed after the scan. Import the folder again to pick up the changes."
    default: plainText(error)
    }
}

func importReason(_ song: ImportSong) -> String {
    switch song.failure?.code {
    case "import_lookup_failed": return "The music service is temporarily unavailable"
    case "import_as_is_missing_tags": return "The file has no artist or title"
    case "import_choice_invalid": return "That release does not fit"
    case "import_target_unwritable": return "The library folder is not writable"
    case "import_disk_full", "download_disk_full": return "The server is out of space"
    case "import_files_gone": return "The files are no longer there."
    case "source_file_changed": return "The files changed after the scan. Import the folder again to pick up the changes."
    case "import_nothing_to_import": return "There is no music in this folder"
    case "importer_broken": return "The server cannot import music right now"
    case "import_no_match" where song.status == .failed: return "No close match found"
    case nil where song.status != .failed, "import_no_match":
        switch song.skipKind {
        case "partly_imported": return "The other songs are already imported"
        case "as_is_missing_tags": return "The file has no artist or title"
        case "choice_invalid": return "That release does not fit"
        default: return "No close match found"
        }
    default: return "Could not be added to your library"
    }
}

/// As Soulbeet's website offers them, without what needs a page to choose a match.
func importSteps(_ song: ImportSong, in mode: ImportMode) -> [ImportStep] {
    switch song.failure?.code {
    case "import_files_gone", "source_file_changed", "import_nothing_to_import": [.remove]
    default:
        // Without a lookup, the files keep their tags anyway.
        mode == .registerAsIs || ["import_target_unwritable", "import_disk_full", "download_disk_full", "importer_broken"].contains(song.failure?.code)
            ? [.tryAgain, .remove] : [.tryAgain, .currentTags, .remove]
    }
}
