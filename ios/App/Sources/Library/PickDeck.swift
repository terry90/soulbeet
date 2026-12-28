import Foundation
import SoulbeetCore

/// A new song that waits for a decision, and is in the library on this phone.
struct WaitingSong: Identifiable, Equatable {
    let row: FfiDiscoveryTrack
    let song: FfiTrack
    var id: String { row.id }
}

/// Which song stands on the card. It stays there when songs before it come or go. As in Soulbeet's Android app.
struct ShownPick: Equatable {
    var at = 0
    var id: String?
    /// The one that left the card. It comes back after Undo, or when the server refused the decision.
    var left: String?

    func follow(_ ids: [String]) -> ShownPick {
        let back = left.flatMap { ids.firstIndex(of: $0) }
        let still = id.flatMap { ids.firstIndex(of: $0) }
        let at = back ?? still ?? (at < ids.count ? at : 0)
        let gone = back != nil ? nil : still == nil ? id ?? left : left
        return ShownPick(at: at, id: ids.indices.contains(at) ? ids[at] : nil, left: gone)
    }

    func next(_ ids: [String]) -> ShownPick {
        guard !ids.isEmpty else { return ShownPick() }
        let at = (at + 1) % ids.count
        return ShownPick(at: at, id: ids[at])
    }
}

/// Why the server picked a song. It sends a sentence, or an object that holds one or a keyword.
func pickReason(_ json: String?) -> String? {
    func filled(_ text: String?) -> String? {
        let text = text?.trimmingCharacters(in: .whitespacesAndNewlines)
        return text?.isEmpty == false ? text : nil
    }
    guard let json = filled(json) else { return nil }
    guard json.hasPrefix("{") || json.hasPrefix("[") else {
        return filled(json.trimmingCharacters(in: CharacterSet(charactersIn: "\"")))
    }
    guard let fields = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] else { return nil }
    for key in ["summary", "label", "reason", "text", "description"] {
        if let sentence = filled(fields[key] as? String) { return sentence }
    }
    let keyword = filled(fields["signal"] as? String) ?? filled(fields["source"] as? String)
    return keyword?.replacingOccurrences(of: "_", with: " ").uppercased()
}

/// The mix a new song belongs to.
func discoveryName(profile: String?, mix: String?) -> String {
    for slug in [profile, mix].compactMap({ $0 }) {
        switch plainSlug(slug) {
        case "balanced", "weekly_radar", "fresh_picks": return "Fresh Picks"
        case "conservative", "comfort", "comfort_zone": return "Comfort Zone"
        case "adventurous", "deep_cuts": return "Deep Cuts"
        default: continue
        }
    }
    return "Fresh Picks"
}
