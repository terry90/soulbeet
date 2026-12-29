import Foundation
import Observation

/// Something that was looked for. What is known stays while it is looked for again.
struct Checked<Value> {
    var known: Value?
    /// Why the last look gave nothing.
    var failure: String?

    @MainActor
    mutating func take(_ result: Result<Value, any Error>) {
        switch result {
        case .success(let found): self = Checked(known: found)
        case .failure(let error): failure = careText(error)
        }
    }
}

/// What Care knows of the library on the server.
@MainActor
@Observable
final class CareStore {
    private(set) var audit = Checked<CareAudit>()
    private(set) var duplicates = Checked<DuplicatesReport>()
    private(set) var lowQuality = Checked<LowQualityReport>()
    private(set) var isScanning = false
    /// Every folder of the user, once all of them were looked through.
    private(set) var folders: [CareAudit.Folder] = []
    /// Nil: all of them.
    private(set) var folder: String?

    var choosesCovers = true
    var choosesLyrics = true
    private(set) var run: CareRun?
    private(set) var isStarting = false
    /// Why the last request about a run failed.
    private(set) var refused: String?
    private var isStopping = false
    /// Runs that this app saw at work. Another result is old news.
    private var seen: Set<String> = []

    let server: any CareAsking
    private let pause: Duration
    /// Another folder or account: an answer from before no longer counts.
    @ObservationIgnored private var turn = 0

    init(server: any CareAsking, pause: Duration = .seconds(2.5)) {
        self.server = server
        self.pause = pause
    }

    // MARK: Looking

    /// Whether the listener opened Care since the start.
    @ObservationIgnored private(set) var hasLooked = false

    /// Three questions that do not wait for each other.
    func scan() async {
        hasLooked = true
        turn += 1
        let turn = turn
        isScanning = true
        async let first: Void = look(turn) { try await $0.audit(folder: $1) } keep: { store, result in
            store.audit.take(result)
            if let found = store.audit.known, store.folder == nil || store.folders.isEmpty { store.folders = found.foldersAudited }
        }
        async let second: Void = look(turn) { try await $0.duplicates(folder: $1) } keep: { $0.duplicates.take($1) }
        // Only the number is needed here.
        async let third: Void = look(turn) { try await $0.lowQuality(folder: $1, filter: .under256, from: 0, most: 1) } keep: {
            $0.lowQuality.take($1)
        }
        _ = await (first, second, third)
        if turn == self.turn { isScanning = false }
    }

    private func look<T: Sendable>(
        _ turn: Int, _ ask: @MainActor (any CareAsking, String?) async throws -> T,
        keep: @MainActor (CareStore, Result<T, any Error>) -> Void
    ) async {
        let result: Result<T, any Error>
        do { result = .success(try await ask(server, folder)) } catch { result = .failure(error) }
        if turn == self.turn { keep(self, result) }
    }

    func choose(folder: String?) async {
        guard folder != self.folder else { return }
        self.folder = folder
        (audit, duplicates, lowQuality) = (.init(), .init(), .init())
        leaveResult()
        await scan()
    }

    // MARK: Finding and adding

    var gaps: CareGaps? { audit.known.map { CareGaps(covers: $0.summary.missingCoverArt, lyrics: $0.summary.missingLyrics) } }
    /// Never what is complete.
    var wantsCovers: Bool { choosesCovers && (gaps?.covers ?? 1) > 0 }
    var wantsLyrics: Bool { choosesLyrics && (gaps?.lyrics ?? 1) > 0 }
    var isRunning: Bool { run?.isOver == false }
    var shownRun: CareRun? { run.flatMap { !$0.isOver || seen.contains($0.jobId) ? $0 : nil } }

    func start() async {
        guard gaps != nil, wantsCovers || wantsLyrics else { return }
        await start { [wantsCovers, wantsLyrics, folder] in
            try await $0.findAndAdd(covers: wantsCovers, lyrics: wantsLyrics, folder: folder)
        }
    }

    /// Whether the server took it.
    @discardableResult
    private func start(_ ask: @MainActor (any CareAsking) async throws -> CareRun) async -> Bool {
        guard !isStarting, !isRunning else { return false }
        isStarting = true
        defer { isStarting = false }
        refused = nil
        let account = account
        do {
            let new = try await ask(server)
            if account == self.account { hear(new) }
            return true
        } catch {
            guard account == self.account else { return false }
            // It may have started after all, or another device was first.
            await askForRun()
            if account == self.account { refused = careText(error) }
            return false
        }
    }

    func stop() async {
        guard isRunning, !isStopping, run?.stopping != true else { return }
        isStopping = true
        defer { isStopping = false }
        let account = account
        do {
            if let answer = try await server.stop(), account == self.account { hear(answer) }
        } catch {
            if account == self.account { refused = careText(error) }
        }
    }

    /// A replacement that was confirmed elsewhere in Care.
    func began(_ new: CareRun) { hear(new) }

    func leaveResult() {
        refused = nil
        if let run, run.isOver { seen.remove(run.jobId) }
    }

    func askForRun() async {
        let account = account
        guard let answer = try? await server.run() as CareRun?? else { return }
        guard account == self.account else { return }
        if let answer {
            hear(answer)
        } else if var lost = run, !lost.isOver {
            // The server was started again.
            lost.state = "failed"
            hear(lost)
        }
    }

    private func hear(_ new: CareRun) {
        if let run, run.jobId == new.jobId, progress(run) > progress(new) { return }
        if run?.jobId != new.jobId || run?.state != new.state { refused = nil }
        if !new.isOver { seen.insert(new.jobId) }
        run = new
    }

    private func progress(_ run: CareRun) -> (Int, Int, Int) {
        (run.isOver ? 2 : run.state == "scanning" ? 1 : 0, run.processed, run.stopping == true ? 1 : 0)
    }

    /// Keeps up to date for as long as the page is open.
    func follow() async {
        let wasRunning = isRunning
        await askForRun()
        // It can have ended while the page was closed.
        if audit.known == nil || wasRunning && !isRunning, !isScanning { await scanOrCancel() }
        while !Task.isCancelled {
            try? await Task.sleep(for: pause)
            guard !Task.isCancelled else { return }
            guard isRunning else { continue }
            await askForRun()
            // What it added changes the counts.
            if !isRunning { await scanOrCancel() }
        }
    }

    /// A look goes on when the page closes, because it takes long on a large library.
    private func scanOrCancel() async {
        let scan = Task { await self.scan() }
        await scan.value
    }

    // MARK: Closing

    @ObservationIgnored private var account = 0

    /// Call when the account changes.
    func close() {
        turn += 1
        account += 1
        (audit, duplicates, lowQuality) = (.init(), .init(), .init())
        (isScanning, isStarting, isStopping) = (false, false, false)
        hasLooked = false
        (folders, folder, run, refused, seen) = ([], nil, nil, nil, [])
        (choosesCovers, choosesLyrics) = (true, true)
    }
}

/// The songs of low quality, and what was asked for them.
@MainActor
@Observable
final class UpgradeList {
    private(set) var filter = QualityFilter.under256
    private(set) var songs: [LowQualitySong] = []
    private(set) var total = 0
    private(set) var failure: String?
    private(set) var isLoading = false
    private var asking: Set<String> = []
    private var answers: [String: String] = [:]
    private let server: any CareAsking
    private let folder: String?
    private let tell: (String) -> Void
    @ObservationIgnored private var turn = 0

    init(server: any CareAsking, folder: String?, tell: @escaping (String) -> Void) {
        self.server = server
        self.folder = folder
        self.tell = tell
    }

    func show(_ filter: QualityFilter) async {
        self.filter = filter
        songs = []
        await load()
    }

    func load() async {
        turn += 1
        await read(from: 0)
    }

    /// Call when a song comes into sight.
    func more(after song: LowQualitySong) async {
        guard !isLoading, songs.count < total, song.id == songs.last?.id else { return }
        await read(from: songs.count)
    }

    private func read(from offset: Int) async {
        let turn = turn
        isLoading = true
        failure = nil
        do {
            let found = try await server.lowQuality(folder: folder, filter: filter, from: offset, most: CareServer.listed)
            guard turn == self.turn else { return }
            let known = Set(offset == 0 ? [] : songs.map(\.id))
            let new = found.items.filter { !known.contains($0.id) }
            songs = offset == 0 ? new : songs + new
            // A list that does not grow has ended.
            total = found.items.isEmpty ? songs.count : found.total
        } catch {
            guard turn == self.turn else { return }
            failure = careText(error)
        }
        isLoading = false
    }

    func status(of song: LowQualitySong) -> String? { answers[song.id] ?? song.activeUpgradeStatus }
    func isAsking(_ song: LowQualitySong) -> Bool { asking.contains(song.id) }

    func upgrade(_ song: LowQualitySong) async {
        guard status(of: song) == nil, asking.insert(song.id).inserted else { return }
        defer { asking.remove(song.id) }
        do {
            let answer = upgradeText(try await server.upgrade(song))
            answers[song.id] = answer.status
            tell(answer.text)
        } catch {
            tell(careText(error))
        }
    }
}
