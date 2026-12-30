import Foundation
import Observation
import SoulbeetCore

/// What the server downloads into the library. The core keeps the list up to date over the live connection.
/// Of what is over, only `memory` knows after a restart.
@MainActor
@Observable
final class TransferStore {
    private(set) var snapshot: FfiTransferSnapshot?
    /// Why the last change did not work.
    private(set) var failure: String?
    private var busy: Set<String> = []
    /// Counts the lists, so that a late answer does not replace a newer one.
    @ObservationIgnored private var lists = 0

    /// The complete list of the connection that the others were last asked for after.
    @ObservationIgnored private var askedAfter: UInt32?
    @ObservationIgnored private var asking: Task<Void, Never>?

    private let memory: TransferMemory
    private let end: @MainActor (String) async throws -> TransferEnd
    private let core: () -> (any SessionCore)?

    init(
        memory: TransferMemory = TransferMemory(), end: @escaping @MainActor (String) async throws -> TransferEnd = { _ in .running },
        core: @escaping () -> (any SessionCore)?
    ) {
        self.memory = memory
        self.end = end
        self.core = core
    }

    /// What needs attention and what is running. Soulbeet's website leaves out one of them.
    var badge: Int { snapshot.map { Int($0.needsAttentionCount) + Int($0.activeCount) } ?? 0 }

    var note: String? {
        guard badge > 0, let snapshot else { return nil }
        let (waiting, active) = (snapshot.needsAttentionCount, snapshot.activeCount)
        return [
            waiting > 0 ? waiting == 1 ? "1 needs attention" : "\(waiting) need attention" : nil, active > 0 ? "\(active)\u{A0}in\u{A0}progress" : nil,
        ].compactMap(\.self).joined(separator: " · ")
    }

    func groups(in section: FfiTransferSection) -> [FfiTransferGroup] {
        (snapshot?.groups.filter { $0.section == section } ?? []) + past.map(\.group).filter { $0.section == section }
    }

    var hasGroups: Bool { snapshot?.groups.isEmpty == false || !past.isEmpty }
    var hasHistory: Bool { snapshot?.history.isEmpty == false || past.contains { $0.stage == .completed } }

    /// The line under a download.
    func text(of group: FfiTransferGroup) -> String { past.first { $0.id == group.groupId }?.text ?? transferText(group) }

    func songs(of group: FfiTransferGroup) -> Int { past.first { $0.id == group.groupId }?.songs ?? group.items.count }

    /// What is over and not in the core's list, the newest first.
    private var past: [PastTransfer] { unlisted.filter { $0.stage != .running }.reversed() }

    private var unlisted: [PastTransfer] {
        let groups = snapshot?.groups ?? []
        let ids = Set(groups.map(\.groupId))
        let jobs = groups.reduce(into: Set<String>()) { $0.formUnion($1.jobs) }
        return memory.all.filter { !ids.contains($0.id) && $0.jobs.isDisjoint(with: jobs) }
    }

    func isBusy(_ group: FfiTransferGroup) -> Bool { busy.contains(group.groupId) }

    func received(_ snapshot: FfiTransferSnapshot) {
        lists += 1
        self.snapshot = snapshot
        memory.open()
        memory.remember(snapshot.groups)
        askForTheRest()
    }

    /// The news of a download comes once. One that ended without the app is not in the next list.
    private func askForTheRest() {
        guard let snapshot, snapshot.freshness == .live, askedAfter != snapshot.lists else { return }
        askedAfter = snapshot.lists
        let missing = unlisted.filter { $0.stage == .running }
        asking?.cancel()
        guard !missing.isEmpty else { return }
        asking = Task { [weak self, end] in
            for past in missing {
                // Without an answer, the next list asks again.
                guard let ends = try? await Self.ends(of: past, end), !Task.isCancelled else { continue }
                self?.settle(past, ends)
            }
        }
    }

    private static func ends(
        of past: PastTransfer, _ end: @MainActor (String) async throws -> TransferEnd
    ) async throws -> [TransferEnd] {
        var ends: [TransferEnd] = []
        for job in past.jobs.sorted() { ends.append(try await end(job)) }
        return ends
    }

    private func settle(_ past: PastTransfer, _ ends: [TransferEnd]) {
        // It can be back in the list by now.
        guard !ends.contains(.running), unlisted.contains(past) else { return }
        let failed = ends.compactMap { if case .failed(let text) = $0 { text } else { nil } }
        let completed = ends.compactMap { if case .completed(let text) = $0 { text } else { nil } }
        if let text = failed.first {
            memory.end(past.id, as: .failed, ends.count == 1 ? text : "\(failed.count) failed")
        } else if let text = completed.first {
            memory.end(past.id, as: .completed, completed.contains("In library") ? "In library" : text)
        } else {
            memory.forget { $0.id == past.id }
        }
    }

    func refresh() async {
        failure = nil
        let before = lists
        guard let core = core(), let new = try? await core.transferSnapshot(), lists == before else { return }
        received(new)
    }

    func stop(_ group: FfiTransferGroup) async {
        let items = stoppable(group)
        await change(group) { try await $0.stopDownloads(items: items) } hasFailed: { [weak self] in
            // It may have finished in the same moment.
            self?.snapshot?.items.contains { items.contains($0.item) && $0.canCancel } == true
        }
    }

    func remove(_ group: FfiTransferGroup) async {
        guard !past.contains(where: { $0.id == group.groupId }) else { return memory.forget { $0.id == group.groupId } }
        await change(group) { [memory] in
            _ = try await $0.dismissTransfers(items: group.removable)
            memory.forget { $0.id == group.groupId }
        }
    }

    /// Imports a finished download again, without choosing a match.
    func importKept(_ group: FfiTransferGroup, as choice: FfiImportChoice) async {
        guard let item = group.keptItem, !isBusy(group) else { return }
        await change(group) { try await $0.resolveImportChoice(item: item, choice: choice, job: nil) }
    }

    /// Without a download.
    func dismissWaiting(_ group: FfiTransferGroup) async {
        guard let waiting = group.waiting else { return }
        await change(group) { [memory] in
            try await $0.dismissWaiting(jobId: waiting.jobId)
            memory.forget { $0.id == group.groupId }
        }
    }

    func matches(of item: String) -> MatchPicker { MatchPicker(item: item, core: core) }

    func clearHistory() async {
        let items = snapshot?.history ?? []
        guard !items.isEmpty else { return memory.forget { $0.stage == .completed } }
        await change(nil) { [memory] in
            _ = try await $0.clearTransferHistory(items: items)
            memory.forget { $0.stage == .completed }
        }
    }

    /// Nothing of this account is left for the next one.
    func close() {
        lists += 1
        snapshot = nil
        failure = nil
        busy = []
        asking?.cancel()
        askedAfter = nil
        memory.close()
    }

    private func change(
        _ group: FfiTransferGroup?, _ action: (any SessionCore) async throws -> Void, hasFailed: () -> Bool = { true }
    ) async {
        guard let core = core() else { return }
        failure = nil
        if let group { busy.insert(group.groupId) }
        var problem: (any Error)?
        do { try await action(core) } catch { problem = error }
        guard core === self.core() else { return }
        await refresh()
        if let group { busy.remove(group.groupId) }
        if let problem, core === self.core(), hasFailed() { failure = plainText(problem) }
    }
}

func stoppable(_ group: FfiTransferGroup) -> [String] { group.items.filter(\.canCancel).map(\.item) }

/// The line under a download, in Soulbeet's words.
func transferText(_ group: FfiTransferGroup) -> String {
    if group.importSent { return "Importing…" }
    switch group.section {
    case .needsSource: return "Choose a source"
    case .needsMatch: return "Choose a match"
    default: break
    }
    let notes = group.notes.map(text)
    return notes.isEmpty ? group.ending.map(text) ?? "" : notes.joined(separator: " · ")
}

private func text(_ note: FfiTransferNote) -> String {
    switch note {
    case .problem(let problem): problemText(problem)
    case .needAttention(1): "1 needs attention"
    case .needAttention(let songs): "\(songs) need attention"
    case .alreadyIn(let songs): "\(songs) already in your library"
    case .importedSongs(let songs): "\(songs) imported"
    case .stillDownloading(let songs): "\(songs) still downloading"
    case .addingSongs(let songs): "\(songs) adding"
    case .cancelled(let songs): "\(songs) cancelled"
    case .failedSongs(let songs): "\(songs) failed"
    case .downloading(let percent): "Downloading \(percent)%"
    case .lastUpdate(let percent): "Last update · \(percent)%"
    case .queued(let atSource, let position):
        "Queued" + (position.map { " #\($0)" } ?? "") + (atSource ? " at source" : "")
    case .waiting(let ahead): "Waiting for library (\(ahead) ahead)"
    case .organizing: "Organizing"
    case .adding: "Adding to library"
    case .imported: "Imported"
    case .checkNeedsUpdate: "Update Soulbeet on your server to check again."
    case .checkGone: "Soulbeet can’t check this song any more. Look for it in your library."
    case .triesAgain(let at):
        "Tries again by itself at "
            + Date(timeIntervalSince1970: TimeInterval(at)).formatted(date: .omitted, time: .shortened)
    }
}

private func text(_ state: FfiTransferState) -> String {
    switch state {
    case .queued: "Queued"
    case .downloading: "Downloading"
    case .waiting: "Waiting"
    case .organizing: "Organizing"
    case .adding: "Adding to library"
    case .inLibrary: "In library"
    case .alreadyInLibrary: "Already in library"
    case .imported: "Imported"
    case .needsMatch: "Needs a match"
    case .needsAttention: "Needs attention"
    case .failed: "Failed"
    case .cancelled: "Cancelled"
    }
}

func problemText(_ problem: FfiTransferProblem) -> String {
    switch problem {
    case .sourceOffline: "The source went offline"
    case .sourceRefused: "The source did not send the file"
    case .tookTooLong: "The source took too long"
    case .badFile: "The file did not pass the quality check"
    case .diskFull: "The server is out of space"
    case .downloadFailed: "The download did not finish"
    case .notAdded: "Could not be added to your library"
    case .addedWithProblem: "Added to your library, but not everything worked"
    case .alreadyOwned: "Already in your library"
    case .notFound: "No source has this song"
    }
}
