import Foundation
import Observation
import SoulbeetCore

/// A download as the app remembers it. The server lists one only until it is over, and the core forgets it with the app.
struct PastTransfer: Codable, Equatable {
    enum Stage: String, Codable { case running, completed, failed, needsAttention }

    var id: String
    /// What the server knows it as. An album can be several.
    var jobs: Set<String>
    var title: String
    var artist: String
    var isAlbum: Bool
    var songs: Int
    var stage: Stage
    /// How it ended, in the words of the list. Empty while it runs.
    var text: String

    init(_ group: FfiTransferGroup) {
        id = group.groupId
        jobs = group.jobs
        title = group.title
        artist = group.artist
        isAlbum = group.isAlbum
        songs = group.items.count
        stage =
            switch group.section {
            case .completed: .completed
            case .failed: .failed
            case .needsAttention: .needsAttention
            case .needsSource, .needsMatch, .inProgress: .running
            }
        text = stage == .running ? "" : transferText(group)
    }

    /// As a row of the list, which can only be taken off it.
    var group: FfiTransferGroup {
        let section: FfiTransferSection =
            switch stage {
            case .running: .inProgress
            case .completed: .completed
            case .failed: .failed
            case .needsAttention: .needsAttention
            }
        return FfiTransferGroup(
            groupId: id, batchId: nil, isAlbum: isAlbum, title: title, artist: artist, section: section, notes: [], ending: nil,
            check: nil, percent: 0, items: [], activeCount: 0, needsAttentionCount: 0, completedCount: 0, keptItem: nil,
            importSent: false, lossyService: nil, main: nil, menu: [], held: [], opensDetails: false,
            details: FfiTransferDetails(
                results: [], lastCheck: nil, service: nil, sources: [], sizeBytes: 0, speedBps: 0, file: nil, keptIn: nil,
                output: nil, jobId: nil),
            removable: [id], waiting: nil)
    }
}

extension FfiTransferGroup {
    var jobs: Set<String> { Set(([details.jobId, waiting?.jobId] + items.map { $0.details?.jobId }).compactMap { $0 }) }
}

/// The downloads of the account, the newest last, in a file on this iPhone.
@MainActor
@Observable
final class TransferMemory {
    /// How many that are over are kept.
    private static let limit = 100

    /// Empty until `open`: the file belongs to the library that is open.
    private(set) var all: [PastTransfer] = []
    @ObservationIgnored private var isOpen = false
    private let file: URL?

    /// Without a file, they last as long as this object.
    init(file: URL? = nil) { self.file = file }

    func open() {
        guard !isOpen else { return }
        isOpen = true
        all = file.flatMap { try? Data(contentsOf: $0) }.flatMap { try? JSONDecoder().decode([PastTransfer].self, from: $0) } ?? []
    }

    /// Another account has another file in the same place.
    func close() {
        isOpen = false
        all = []
    }

    func remember(_ groups: [FfiTransferGroup]) {
        guard !groups.isEmpty else { return }
        change { all in
            for group in groups {
                var new = PastTransfer(group)
                let old = all.firstIndex { $0.id == new.id }
                // After a restart, the server lists only the songs of an album that are not over.
                if let old, all[old].songs > new.songs {
                    (new.title, new.artist) = (all[old].title, all[old].artist)
                    (new.isAlbum, new.songs) = (all[old].isAlbum, all[old].songs)
                }
                if let old, all[old].stage == new.stage { all[old] = new } else {
                    if let old { all.remove(at: old) }
                    all.append(new)
                }
                // A song has another row when it comes from another source.
                all.removeAll { $0.id != new.id && !$0.jobs.isDisjoint(with: new.jobs) }
            }
        }
    }

    func end(_ id: String, as stage: PastTransfer.Stage, _ text: String) {
        change { all in
            guard let index = all.firstIndex(where: { $0.id == id }) else { return }
            var ended = all.remove(at: index)
            (ended.stage, ended.text) = (stage, text)
            all.append(ended)
        }
    }

    func forget(where isGone: (PastTransfer) -> Bool) { change { $0.removeAll(where: isGone) } }

    /// The list comes with every step of a download, so the file is written only for news.
    private func change(_ edit: (inout [PastTransfer]) -> Void) {
        guard isOpen else { return }
        var new = all
        edit(&new)
        var tooMany = new.count { $0.stage != .running } - Self.limit
        new.removeAll { past in
            guard tooMany > 0, past.stage != .running else { return false }
            tooMany -= 1
            return true
        }
        guard new != all else { return }
        all = new
        guard let file, let data = try? JSONEncoder().encode(new) else { return }
        // As the library, readable while the phone is locked.
        try? data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
}
