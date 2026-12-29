import Foundation
import Observation
import SoulbeetCore

/// What the server downloads into the library. The core keeps the list up to date over the live connection.
@MainActor
@Observable
final class TransferStore {
    private(set) var snapshot: FfiTransferSnapshot?
    /// Why the last change did not work.
    private(set) var failure: String?
    private var busy: Set<String> = []
    /// Counts the lists, so that a late answer does not replace a newer one.
    @ObservationIgnored private var lists = 0

    private let core: () -> (any SessionCore)?

    init(core: @escaping () -> (any SessionCore)?) { self.core = core }

    /// What needs attention, or else what is running. As on Soulbeet's website.
    var badge: Int {
        guard let snapshot else { return 0 }
        return Int(snapshot.needsAttentionCount > 0 ? snapshot.needsAttentionCount : snapshot.activeCount)
    }

    var note: String? {
        guard badge > 0, let snapshot else { return nil }
        if snapshot.needsAttentionCount > 0 { return badge == 1 ? "1 needs attention" : "\(badge) need attention" }
        return "\(badge) in progress"
    }

    func groups(in section: FfiTransferSection) -> [FfiTransferGroup] {
        snapshot?.groups.filter { $0.section == section } ?? []
    }

    func isBusy(_ group: FfiTransferGroup) -> Bool { busy.contains(group.groupId) }

    func received(_ snapshot: FfiTransferSnapshot) {
        lists += 1
        self.snapshot = snapshot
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
        await change(group) { _ = try await $0.dismissTransfers(items: group.removable) }
    }

    /// Imports a finished download again, without choosing a match.
    func importKept(_ group: FfiTransferGroup, as choice: FfiImportChoice) async {
        guard let item = group.keptItem, !isBusy(group) else { return }
        await change(group) { try await $0.resolveImportChoice(item: item, choice: choice, job: nil) }
    }

    /// Without a download.
    func dismissWaiting(_ group: FfiTransferGroup) async {
        guard let waiting = group.waiting else { return }
        await change(group) { try await $0.dismissWaiting(jobId: waiting.jobId) }
    }

    func matches(of item: String) -> MatchPicker { MatchPicker(item: item, core: core) }

    func clearHistory() async {
        let items = snapshot?.history ?? []
        await change(nil) { _ = try await $0.clearTransferHistory(items: items) }
    }

    /// Nothing of this account is left for the next one.
    func close() {
        lists += 1
        snapshot = nil
        failure = nil
        busy = []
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
