import SoulbeetCore

/// The server's counters for each area of the library. A higher number means something changed.
struct Revisions {
    private var epoch: String?
    private var numbers: [String: UInt64] = [:]
    private var inboxEpoch: String?
    private var inbox: UInt64 = 0
    private static let areas: Set = ["library", "playlists", "curation", "mixes", "discovery", "settings"]

    /// Whether anything changed since the last connection. The counters start again with the server.
    mutating func connected(epoch: String, _ revisions: FfiDomainRevisions) -> Bool {
        let new = [
            "library": revisions.library, "playlists": revisions.playlists, "curation": revisions.curation,
            "mixes": revisions.mixes, "discovery": revisions.discovery, "settings": revisions.settings,
        ]
        defer {
            self.epoch = epoch
            numbers = new
        }
        return epoch != self.epoch || new.contains { $0.value > numbers[$0.key] ?? 0 }
    }

    /// The same for notifications, which are not part of the library.
    mutating func inboxConnected(epoch: String, _ number: UInt64) -> Bool {
        defer {
            inboxEpoch = epoch
            inbox = number
        }
        return epoch != inboxEpoch || number > inbox
    }

    /// Two announcements can come for one notification.
    mutating func inboxChanged(number: UInt64) -> Bool {
        guard number > inbox else { return false }
        inbox = number
        return true
    }

    /// Whether this announcement is new and about the library.
    mutating func changed(area: String, number: UInt64) -> Bool {
        guard Self.areas.contains(area) else { return false }
        if let known = numbers[area], number <= known { return false }
        numbers[area] = number
        return true
    }
}
