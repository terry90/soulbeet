import Foundation

/// Where the music was when iOS closed the app. Holds no address.
struct CastMemory {
    struct Entry: Codable, Equatable {
        let speaker: String
        let session: String
        let date: Date
    }

    private static let key = "castSpeaker"
    let defaults: UserDefaults?

    func save(_ entry: Entry) { defaults?.set(try? JSONEncoder().encode(entry), forKey: Self.key) }
    func clear() { defaults?.removeObject(forKey: Self.key) }

    /// For twelve hours. After that, the music there is hardly ours.
    func load(now: Date = .now) -> Entry? {
        guard let data = defaults?.data(forKey: Self.key), let entry = try? JSONDecoder().decode(Entry.self, from: data),
            (0..<12 * 3600).contains(now.timeIntervalSince(entry.date))
        else { return nil }
        return entry
    }
}
