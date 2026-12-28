import Foundation
import Observation

/// The copies that are worse without a doubt: the same recording, in a folder of the user, and either
/// lossy beside lossless or of the same type with a lower known bit rate.
func lowerQualityCopies(_ group: DuplicateGroup) -> [String] {
    guard group.sameRecording == true,
        let best = group.copies.first(where: { $0.songId == group.recommendedKeepSongId && $0.isOwnFolder })
    else { return [] }
    return group.copies.filter { copy in
        guard copy.isOwnFolder, copy.songId != best.songId, let type = copy.format?.lowercased(), let better = best.format?.lowercased(),
            lossyTypes.contains(type)
        else { return false }
        if losslessTypes.contains(better) { return true }
        let (rate, betterRate) = (copy.bitrateKbps ?? 0, best.bitrateKbps ?? 0)
        return type == better && rate > 0 && rate < betterRate
    }.map(\.songId)
}

/// The same types as on the server. An unknown one is never judged.
private let lossyTypes: Set = ["mp3", "aac", "m4a", "m4b", "ogg", "oga", "opus", "vorbis", "wma", "mpc", "musepack", "mp2", "ac3", "eac3"]
private let losslessTypes: Set = ["flac", "alac", "wav", "aiff", "aif", "ape", "wv", "wavpack", "dsd", "dsf", "dff"]

/// What the server would do with the chosen copies.
struct DeletePreview: Decodable, Equatable, Sendable {
    struct Entry: Decodable, Equatable, Sendable, Identifiable {
        struct Guard: Decodable, Equatable, Sendable {
            struct Protection: Decodable, Equatable, Sendable { let kind: String }
            let isPendingDiscovery, canDelete, soleOwner: Bool
            let otherListeners: [Protection]?
            let ownPlaylists: [String]?
        }
        let songId, title, artist, album: String
        let format: String?
        let bitrateKbps: Int?
        let fileSizeBytes: Int64
        let `guard`: Guard
        var id: String { songId }

        var isGoing: Bool {
            !`guard`.isPendingDiscovery && `guard`.canDelete && `guard`.soleOwner && (`guard`.otherListeners ?? []).isEmpty
        }
        /// Why it stays. The server's own text can name other people and folders.
        var reason: String? {
            if isGoing { return nil }
            if `guard`.isPendingDiscovery { return "A Discovery song that is not kept yet" }
            return switch `guard`.otherListeners?.first?.kind {
            case "other_listener_mark": "Another listener has marked it"
            case "other_listener_playlist": "In another listener’s playlist"
            case "unreadable_listener": "Another listener’s account could not be checked"
            case "outside_library": "Outside your library folders"
            case "path_unresolved": "Its file could not be found"
            case "in_use": "In use by a download or import"
            default: "Protected by your server"
            }
        }
    }
    let entries: [Entry]
    let confirmation: DeleteConfirmation?
    let deletableCount: Int
    let reclaimableBytes: Int64

    /// Only when it names exactly the copies that are shown as going.
    var confirmable: DeleteConfirmation? {
        guard let confirmation, deletableCount > 0, confirmation.songIds.count == deletableCount,
            entries.filter(\.isGoing).map(\.songId) == confirmation.songIds
        else { return nil }
        return confirmation
    }
}

/// Goes back to the server as it came.
struct DeleteConfirmation: Decodable, Equatable, Sendable {
    let reviewId: String
    let songIds: [String]
}

struct DeleteResult: Decodable, Equatable, Sendable {
    let deletedCount, protectedCount, blockedCount: Int
}

/// Removes copies of songs that are there more than once. Nothing goes without a review.
@MainActor
@Observable
final class DuplicateReview {
    /// The server takes no more at once.
    static let most = 50

    private(set) var groups: [DuplicateGroup]
    /// By song. A value is the better copy that an automatic choice relies on.
    private(set) var chosen: [String: String?] = [:]
    private(set) var preview: DeletePreview?
    private(set) var result: String?
    private(set) var problem: String?
    private(set) var isChecking = false
    private(set) var isRemoving = false
    /// Copies elsewhere are only shown. Nil: every folder of the user counts.
    private let folder: String?
    private let server: any CareDeleting
    private let onRemoved: () -> Void

    init(groups: [DuplicateGroup], folder: String? = nil, server: any CareDeleting, onRemoved: @escaping () -> Void) {
        self.groups = groups
        self.folder = folder
        self.server = server
        self.onRemoved = onRemoved
    }

    var isBusy: Bool { isChecking || isRemoving }
    var hasLowerQuality: Bool { groups.contains { !worse($0).isEmpty } }

    /// After another look through the library. The choices belong to the old list.
    func show(_ groups: [DuplicateGroup]) {
        guard groups != self.groups, !isRemoving else { return }
        self.groups = groups
        chosen = [:]
        preview = nil
    }

    func isInReach(_ copy: DuplicateCopy) -> Bool { copy.isOwnFolder && (folder == nil || copy.folderId == folder) }

    private func worse(_ group: DuplicateGroup) -> [String] {
        let reachable = Set(group.copies.filter(isInReach).map(\.songId))
        return lowerQualityCopies(group).filter(reachable.contains)
    }

    func canChoose(_ id: String) -> Bool {
        guard !isBusy, let group = groups.first(where: { $0.copies.contains { $0.songId == id } }),
            group.copies.contains(where: { $0.songId == id && isInReach($0) })
        else { return false }
        if chosen[id] != nil { return true }
        // One copy of every song stays.
        return chosen.count < Self.most && group.copies.contains { $0.songId != id && chosen[$0.songId] == nil }
    }

    func toggle(_ id: String) {
        guard !isBusy else { return }
        preview = nil
        if chosen.removeValue(forKey: id) != nil { return }
        // What relied on this copy is no longer sure, which can also free a place.
        let relying = chosen.filter { $0.value == id }
        relying.keys.forEach { chosen.removeValue(forKey: $0) }
        guard canChoose(id) else { return relying.forEach { chosen.updateValue($0.value, forKey: $0.key) } }
        chosen.updateValue(nil, forKey: id)
    }

    func chooseLowerQuality() {
        guard !isBusy else { return }
        preview = nil
        let worse = groups.flatMap { group in worse(group).map { ($0, group.recommendedKeepSongId) } }
        chosen = Dictionary(worse.prefix(Self.most).map { ($0.0, $0.1) }, uniquingKeysWith: { first, _ in first })
    }

    func clear() {
        guard !isBusy else { return }
        chosen = [:]
        preview = nil
    }

    /// Asks the server what may go. Changes nothing.
    func check() async {
        guard !isBusy, !chosen.isEmpty else { return }
        isChecking = true
        defer { isChecking = false }
        (problem, result, preview) = (nil, nil, nil)
        do { preview = try await server.previewDelete(chosen) } catch { problem = careText(error) }
    }

    func leaveReview() {
        guard !isRemoving else { return }
        preview = nil
        problem = nil
    }

    /// Call only after the user has confirmed it.
    func remove() async {
        guard !isBusy, let confirmation = preview?.confirmable else { return }
        isRemoving = true
        defer { isRemoving = false }
        problem = nil
        do {
            let done = try await server.delete(confirmation)
            let kept = done.protectedCount + done.blockedCount
            result = [
                done.deletedCount > 0 || kept == 0 ? "\(copies(done.deletedCount)) \(done.deletedCount == 1 ? "was" : "were") removed." : nil,
                kept > 0 ? "\(copies(kept)) \(kept == 1 ? "was" : "were") kept." : nil,
            ].compactMap(\.self).joined(separator: " ")
            preview = nil
            chosen = [:]
            onRemoved()
        } catch {
            switch fate(of: error) {
            // The review is still good.
            case .notSent: problem = careText(error)
            case .refused:
                preview = nil
                problem =
                    (error as? ServerRefusal)?.code == "delete_changed_since_preview"
                    ? "Something changed after your review, so nothing was removed. Review the copies again." : careText(error)
            case .unknown:
                preview = nil
                chosen = [:]
                problem = "Could not tell whether the copies were removed. Look at the new list."
                onRemoved()
            }
        }
    }

    private func copies(_ count: Int) -> String { count == 1 ? "1 copy" : "\(count) copies" }
}

@MainActor
protocol CareDeleting {
    func previewDelete(_ chosen: [String: String?]) async throws -> DeletePreview
    func delete(_ confirmation: DeleteConfirmation) async throws -> DeleteResult
}
