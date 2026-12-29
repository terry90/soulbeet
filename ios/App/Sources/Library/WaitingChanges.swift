import Foundation
import SoulbeetCore

/// A change made on this phone that the server does not have yet.
struct WaitingChange: Identifiable, Equatable {
    let id: Int64
    let songID: String
    let text: String
    /// The core gave up and tries again only when asked.
    let hasFailed: Bool
}

/// The core's own error text is left out, because it can hold an address.
func waitingChanges(pending: [FfiOutboxRow], failed: [FfiOutboxRow]) -> [WaitingChange] {
    // "refused" marks a change the server said no to. The app tells those in another way.
    (failed + pending).filter { $0.kind != "refused" }.map {
        WaitingChange(id: $0.seq, songID: $0.songId, text: text(of: $0), hasFailed: $0.deadLetter)
    }
}

private func text(of row: FfiOutboxRow) -> String {
    struct Details: Decodable {
        var starred: Bool?
        var rating: Int?
    }
    let details = try? JSONDecoder().decode(Details.self, from: Data(row.payloadJson.utf8))
    switch (row.kind, details?.starred, details?.rating) {
    case ("star", true?, _): return "Favorite"
    case ("star", false?, _): return "Remove from Favorites"
    case ("rate", _, 0?): return "Remove rating"
    case ("rate", _, 1?): return "Rate 1 star"
    case ("rate", _, let stars?): return "Rate \(stars) stars"
    case ("keep", _, _): return "Keep"
    case ("drop", _, _): return "Drop"
    case ("scrobble", _, _): return "Count a play"
    default: return "Change"
    }
}
