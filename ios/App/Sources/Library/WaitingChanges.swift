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
    case ("star", true?, _): return SettingsWord.hearted.text
    case ("star", false?, _): return SettingsWord.unhearted.text
    case ("rate", _, 0?): return SettingsWord.unrated.text
    case ("rate", _, let stars?): return SettingsWord.rated.text(["rating": "\(stars)"])
    case ("keep", _, _): return SettingsWord.kept.text
    case ("drop", _, _): return SettingsWord.dropped.text
    case ("scrobble", _, _): return SettingsWord.played.text
    default: return SettingsWord.pendingChanges.text
    }
}
