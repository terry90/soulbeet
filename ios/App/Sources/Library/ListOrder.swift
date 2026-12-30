import Foundation
import SoulbeetCore

/// What a list can be sorted by.
enum SortKey: String {
    case recentlyAdded, recentlyDownloaded, title, artist, album, plays, rating, year, duration
    /// The order on the server.
    case custom

    var title: String {
        switch self {
        case .recentlyAdded: "Recently Added"
        case .recentlyDownloaded: "Recently Downloaded"
        case .title: "Title"
        case .artist: "Artist"
        case .album: "Album"
        case .plays: "Most Played"
        case .rating: "Rating"
        case .year: "Year"
        case .duration: "Duration"
        case .custom: "Custom Order"
        }
    }

    /// Names start with A. Everything else starts with the newest, the most or the longest.
    fileprivate var startsLow: Bool {
        switch self {
        case .title, .artist, .album, .custom: true
        case .recentlyAdded, .recentlyDownloaded, .plays, .rating, .year, .duration: false
        }
    }
}

struct ListOrder: Equatable {
    var key: SortKey
    /// Not as the option starts by itself.
    var isReversed = false
    /// From A to Z, or from the lowest to the highest.
    var isAscending: Bool { key.startsLow != isReversed }
}

/// The lists that can be sorted. Each has its own choice.
enum SortedList: Hashable {
    case songs, albums, favorites, downloaded
    case playlist(id: String, isMix: Bool)

    var options: [SortKey] {
        switch self {
        case .songs: [.title, .artist, .album, .recentlyAdded, .plays, .rating, .year, .duration]
        case .albums: [.title, .artist, .recentlyAdded, .year]
        case .favorites: [.recentlyAdded, .title, .artist, .album]
        case .downloaded: [.recentlyDownloaded, .title, .artist, .album, .year]
        case .playlist: [.recentlyAdded, .title, .artist, .album, .custom]
        }
    }

    /// The songs of a mix came all at once, so that the last one is not the newest.
    var standard: ListOrder {
        if case .playlist(_, isMix: true) = self { return ListOrder(key: .custom) }
        return ListOrder(key: options[0])
    }
}

extension FfiPlaylist {
    /// Filled by the server and not by the user.
    var isMix: Bool { isSmart || !(slug ?? "").isEmpty }
}

/// The pinned ones in the order of `pins`, then the others in their own.
func pinnedFirst(_ playlists: [FfiPlaylist], pins: [String]) -> [FfiPlaylist] {
    pins.compactMap { id in playlists.first { $0.id == id } } + playlists.filter { !pins.contains($0.id) }
}

/// `to` counts as in a list's `onMove`: before the moved ones are taken out. After the last pin means the end of the pins.
func moved(_ pins: [String], from: IndexSet, to: Int) -> [String] {
    let moving = pins.indices.filter(from.contains).map { pins[$0] }
    let isLeft = { (index: Int) in !from.contains(index) }
    return pins.indices.prefix(to).filter(isLeft).map { pins[$0] } + moving
        + pins.indices.dropFirst(to).filter(isLeft).map { pins[$0] }
}

/// Which of the same songs in a playlist stands at `index` of the sorted list, counted from the playlist's start.
func occurrence(at index: Int, in shown: [String], sorted order: ListOrder) -> Int {
    let before = shown[..<index].count { $0 == shown[index] }
    // Only these two turn the whole playlist around. Otherwise the same songs keep their order.
    let isTurned = order.key == .custom ? order.isReversed : order.key == .recentlyAdded && !order.isReversed
    return isTurned ? shown.count { $0 == shown[index] } - 1 - before : before
}

/// How the songs came from the core.
enum GivenOrder { case oldestFirst, newestFirst }

func sorted(_ songs: [FfiTrack], by order: ListOrder, given: GivenOrder) -> [FfiTrack] {
    /// Keeps an album together, also one of many artists.
    func album(_ a: FfiTrack, _ b: FfiTrack) -> ComparisonResult {
        first(
            names(a.albumName, b.albumName), values(a.albumId ?? "", b.albumId ?? ""), values(a.discNumber ?? 0, b.discNumber ?? 0),
            values(a.trackNumber ?? 0, b.trackNumber ?? 0))
    }
    switch order.key {
    case .recentlyAdded, .recentlyDownloaded:
        return (given == .oldestFirst) != order.isReversed ? songs.reversed() : songs
    case .custom:
        return order.isReversed ? songs.reversed() : songs
    case .title:
        return songs.sorted(order, { names($0.title, $1.title) }) { first(names($0.artistName, $1.artistName), album($0, $1)) }
    case .artist:
        return songs.sorted(order, { names($0.artistName, $1.artistName) }) { first(album($0, $1), names($0.title, $1.title)) }
    case .album:
        return songs.sorted(order, { names($0.albumName, $1.albumName) }) { first(album($0, $1), names($0.title, $1.title)) }
    case .year, .rating:
        return knownFirst(songs, order, order.key == .year ? \.year : \.rating) { first(album($0, $1), names($0.title, $1.title)) }
    case .plays:
        return songs.sorted(order, { values($1.playCount, $0.playCount) }) { first(album($0, $1), names($0.title, $1.title)) }
    case .duration:
        return songs.sorted(order, { values($1.durationSecs, $0.durationSecs) }) { first(album($0, $1), names($0.title, $1.title)) }
    }
}

extension FfiTrack {
    fileprivate var rating: Int64? { userRating }
}

/// The same, but away from the main thread: thousands of songs take long enough to stop an animation.
@concurrent
func sortedAside(_ songs: [FfiTrack], by order: ListOrder, given: GivenOrder) async -> [FfiTrack] {
    sorted(songs, by: order, given: given)
}

/// Away from the main thread, too. The newest comes first in `albums` when they are sorted by that.
@concurrent
func sortedAside(_ albums: [FfiAlbum], by order: ListOrder) async -> [FfiAlbum] { sorted(albums, by: order) }

/// The newest download comes first in `albums`. They have no plays or stars.
func sorted(_ albums: [FfiAlbum], by order: ListOrder) -> [FfiAlbum] {
    switch order.key {
    case .recentlyAdded, .recentlyDownloaded, .custom, .plays, .rating: order.isReversed ? albums.reversed() : albums
    case .title, .album: albums.sorted(order, { names($0.name, $1.name) }) { names($0.artistName, $1.artistName) }
    case .artist: albums.sorted(order, { names($0.artistName, $1.artistName) }) { names($0.name, $1.name) }
    case .year: knownFirst(albums, order, \.year) { names($0.name, $1.name) }
    case .duration: albums.sorted(order, { values($1.durationSecs, $0.durationSecs) }) { names($0.name, $1.name) }
    }
}

/// The newest download comes first in `playlists`. They have nothing else than a name.
func sorted(_ playlists: [FfiPlaylist], by order: ListOrder) -> [FfiPlaylist] {
    switch order.key {
    case .recentlyAdded, .recentlyDownloaded, .custom: order.isReversed ? playlists.reversed() : playlists
    case .title, .artist, .album, .year, .plays, .rating, .duration: playlists.sorted(order, { names($0.name, $1.name) }) { _, _ in .orderedSame }
    }
}

// MARK: Comparing

/// As in the Finder: large and small letters are the same, and 2 comes before 10.
private func names(_ a: String, _ b: String) -> ComparisonResult { a.localizedStandardCompare(b) }

private func values<Value: Comparable>(_ a: Value, _ b: Value) -> ComparisonResult {
    a < b ? .orderedAscending : a > b ? .orderedDescending : .orderedSame
}

/// The first one that is not equal.
private func first(_ results: ComparisonResult...) -> ComparisonResult { results.first { $0 != .orderedSame } ?? .orderedSame }

/// The highest first. Those without a year or stars come last in both directions.
private func knownFirst<Item>(
    _ items: [Item], _ order: ListOrder, _ number: (Item) -> Int64?, then: (Item, Item) -> ComparisonResult
) -> [Item] {
    let known = items.filter { number($0) ?? 0 > 0 }, unknown = items.filter { number($0) ?? 0 <= 0 }
    return known.sorted(order, { values(number($1) ?? 0, number($0) ?? 0) }, then: then)
        + unknown.sorted(ListOrder(key: order.key), { _, _ in .orderedSame }, then: then)
}

extension Array {
    /// Reversing turns only the chosen key around. Equal ones keep the order of `then`, and after that their own.
    fileprivate func sorted(
        _ order: ListOrder, _ key: (Element, Element) -> ComparisonResult, then: (Element, Element) -> ComparisonResult
    ) -> [Element] {
        enumerated().sorted { a, b in
            let result = key(a.element, b.element)
            if result != .orderedSame { return (result == .orderedAscending) != order.isReversed }
            let next = then(a.element, b.element)
            return next == .orderedSame ? a.offset < b.offset : next == .orderedAscending
        }.map(\.element)
    }
}
