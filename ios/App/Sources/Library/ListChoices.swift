import Foundation
import Observation

/// How the user arranged the lists: what they are sorted by, and which playlists stand on top.
/// Only on this phone, and for every account apart. It stays after signing out.
@MainActor
@Observable
final class ListChoices {
    private struct Saved: Codable {
        /// Ids of playlists, the newest pin first.
        var pins: [String] = []
        /// By list, the option and a minus before it when reversed. Text, because another version may have other options.
        var orders: [String: String] = [:]
    }

    private static let key = "listChoices"
    private var saved: [String: Saved]
    @ObservationIgnored private let defaults: UserDefaults?
    private let account: () -> Account?

    /// Without defaults, the choices last as long as this object.
    init(defaults: UserDefaults? = nil, account: @escaping () -> Account?) {
        self.defaults = defaults
        self.account = account
        saved = defaults?.data(forKey: Self.key).flatMap { try? JSONDecoder().decode([String: Saved].self, from: $0) } ?? [:]
    }

    private var mine: Saved { account().flatMap { saved[name(of: $0)] } ?? Saved() }
    private func name(of account: Account) -> String { "\(account.server.absoluteString) \(account.userID)" }

    private func change(_ edit: (inout Saved) -> Void) {
        guard let account = account() else { return }
        edit(&saved[name(of: account), default: Saved()])
        defaults?.set(try? JSONEncoder().encode(saved), forKey: Self.key)
    }

    // MARK: Sorting

    func order(of list: SortedList) -> ListOrder { chosen(for: list) ?? list.standard }

    /// Nil as long as the user chose nothing.
    func chosen(for list: SortedList) -> ListOrder? {
        let text = mine.orders[list.name] ?? ""
        let isReversed = text.hasPrefix("-")
        if let key = SortKey(rawValue: isReversed ? String(text.dropFirst()) : text), list.options.contains(key) {
            return ListOrder(key: key, isReversed: isReversed)
        }
        return list == .songs && text.isEmpty ? oldSongOrder : nil
    }

    /// The same option again turns the list around.
    func choose(_ key: SortKey, for list: SortedList) {
        let now = order(of: list)
        let isReversed = now.key == key && !now.isReversed
        change { $0.orders[list.name] = (isReversed ? "-" : "") + key.rawValue }
    }

    /// Before 0.6.5 only Songs could be sorted.
    private var oldSongOrder: ListOrder? {
        guard account() != nil, let title = defaults?.string(forKey: "songOrder") else { return nil }
        return SortedList.songs.options.first { $0.title == title }.map { ListOrder(key: $0) }
    }

    // MARK: Pinned playlists

    var pinnedPlaylists: [String] { mine.pins }

    func setPinned(_ on: Bool, playlist id: String) {
        guard mine.pins.contains(id) != on else { return }
        change { if on { $0.pins.insert(id, at: 0) } else { $0.pins.removeAll { $0 == id } } }
    }

    /// The pinned playlists of the page in their new order. Pins that are not on the page keep their places.
    func arrangePins(_ ids: [String]) {
        var next = ids.filter(mine.pins.contains).makeIterator()
        let pins = mine.pins.map { ids.contains($0) ? next.next() ?? $0 : $0 }
        if pins != mine.pins { change { $0.pins = pins } }
    }
}

extension SortedList {
    fileprivate var name: String {
        switch self {
        case .songs: "songs"
        case .albums: "albums"
        case .favorites: "favorites"
        case .downloaded: "downloaded"
        case .playlist(let id, _): "playlist \(id)"
        }
    }
}
