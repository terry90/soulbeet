import Foundation
import SoulbeetCore

/// A song the server is trying out, until somebody decides.
struct Pick: Equatable {
    let id: String
    let expires: Date?
}

/// By song. Only those that still wait for a decision.
func picks(_ rows: [FfiDiscoveryTrack]) -> [String: Pick] {
    let waiting = rows.filter { $0.status.lowercased() == "pending" }
    return Dictionary(
        waiting.compactMap { row in row.songId.map { ($0, Pick(id: row.id, expires: row.expiresAt.flatMap(serverDate))) } }
    ) { first, _ in first }
}

/// Nil when the server did not say. The last day is 0.
func daysLeft(_ pick: Pick, now: Date = .now) -> Int? {
    pick.expires.map { max(0, Int(($0.timeIntervalSince(now) / 86_400).rounded(.down))) }
}

func daysText(_ days: Int) -> String {
    switch days {
    case 0: "Last day"
    case 1: "1 day left"
    default: "\(days) days left"
    }
}
