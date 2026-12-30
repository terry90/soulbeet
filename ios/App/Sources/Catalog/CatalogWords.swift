import Foundation
import SoulbeetCore

extension CatalogSlot {
    /// Changes when the button gets another meaning, not with the percentage.
    var kind: String {
        switch self {
        case .get: "get"
        case .getting: "getting"
        case .choose: "choose"
        case .failed: "failed"
        case .inTransfers: "transfers"
        case .ready: "ready"
        }
    }
}

/// What VoiceOver says of the button in a row.
func slotLabel(_ slot: CatalogSlot, title: String, isSong: Bool) -> String {
    switch slot {
    case .get: isSong ? "Download and play \(title)" : "Download \(title)"
    case .getting(let percent?, isOld: false): "Downloading \(title), \(percent)%"
    case .getting: "Downloading \(title)"
    case .choose: "Choose a source for \(title)"
    case .failed: "Try again to download \(title)"
    case .inTransfers: "View transfer of \(title)"
    case .ready: "Play \(title)"
    }
}

/// Stands in the place of the artist while something happens.
func slotNote(_ slot: CatalogSlot) -> String? {
    switch slot {
    case .get, .ready, .getting(nil, isOld: true): nil
    case .getting(let percent?, isOld: true): "Last update · \(percent)%"
    case .getting: "Downloading"
    case .choose: "Choose a source"
    case .failed(let reason): reason ?? "Couldn’t download"
    case .inTransfers(let needsAttention): needsAttention ? "Needs attention" : "Imported"
    }
}

/// Play can come under the finger that pressed a second time.
func isTooSoonToPress(changedAt: Date, now: Date) -> Bool { now.timeIntervalSince(changedAt) < 0.3 }

func fansText(_ count: UInt64?, locale: Locale = .current) -> String? {
    guard let count, count > 0 else { return nil }
    if count == 1 { return "1 fan" }
    if count < 1_000 { return "\(count) fans" }
    let thousands = (Double(count) / 100).rounded() / 10
    let (number, unit) = thousands < 1_000 ? (thousands, "K") : ((Double(count) / 100_000).rounded() / 10, "M")
    return number.formatted(.number.precision(.fractionLength(0...1)).grouping(.never).locale(locale)) + unit + " fans"
}

func providerName(_ provider: String) -> String {
    switch provider.trimmingCharacters(in: .whitespaces).lowercased() {
    case "musicbrainz": "MusicBrainz"
    case "deezer": "Deezer"
    default: provider
    }
}

/// The kinds of release that have a tab on the page of an artist.
enum ReleaseKind: CaseIterable {
    case albums, eps, singles

    init(_ album: FfiOnlineAlbumMatch) {
        let kinds = ["album": ReleaseKind.albums, "ep": .eps, "single": .singles]
        self = album.releaseTypes.lazy.compactMap { kinds[$0.trimmingCharacters(in: .whitespaces).lowercased()] }.first ?? .albums
    }

    var title: String {
        switch self {
        case .albums: "Albums"
        case .eps: "EPs"
        case .singles: "Singles"
        }
    }
}

/// Year and kind of a release.
func releaseFacts(_ album: FfiOnlineAlbumMatch) -> [String] {
    var facts = [releaseYear(album)].compactMap { $0 }
    for type in album.releaseTypes.compactMap(\.unlessBlank) {
        let word = type.lowercased() == "ep" ? "EP" : type.prefix(1).uppercased() + type.dropFirst()
        if !facts.contains(word) { facts.append(word) }
    }
    return facts
}

func releaseYear(_ album: FfiOnlineAlbumMatch) -> String? {
    guard let year = album.releaseDate?.prefix(4), year.count == 4, year.allSatisfy(\.isNumber), year != "0000" else { return nil }
    return String(year)
}

extension FfiOnlineTrackMatch {
    /// Nil for a song that belongs to no album.
    var onlineAlbum: FfiOnlineAlbumMatch? {
        guard let id = albumId?.unlessBlank else { return nil }
        return keyedAlbum(
            album: FfiOnlineAlbumMatch(
                id: id, title: album, artist: artist, artistId: artistId, releaseDate: year.map { "\($0)" }, coverUrl: coverUrl,
                mbid: releaseMbid, releaseTypes: [], trackCount: nil, provider: provider, nameKey: nil, libraryKey: nil,
                releaseGroupMbid: releaseGroupMbid))
    }
}

extension FfiCatalogWhy {
    /// Something could not be reached, and asking again may help.
    var canRetry: Bool { self == .timedOut || self == .failed }
    var needsServer: Bool { self == .signedOut || self == .notConnected }
}

/// Why the catalog shows nothing. The words of Soulbeet's website.
func catalogWords(_ end: FfiCatalogEnd, tab: SearchTab) -> (title: String, text: String?) {
    let retry = "Try “\(end.words)” again or search another source."
    return switch end.why {
    case .timedOut: ("Catalog took too long", retry)
    case .failed: ("Couldn’t reach the catalog", retry)
    case .signedOut: ("Your session has ended", "Sign in again to search the catalog.")
    case .notConnected: ("No connection to the server", "Try again when it is back.")
    case .notThere: ("Not in the catalog", "The catalog doesn’t have “\(end.words)” any more.")
    case .nothing: ("No catalog matches", "Check “\(end.words)” or search another source.")
    case .allOwned: ("Already in your library", end.offersAll ? nil : "The catalog has nothing else for “\(end.words)”.")
    case .otherTab: (nothingText(tab), "There are other matches for “\(end.words)”.")
    }
}

private func nothingText(_ tab: SearchTab) -> String {
    switch tab {
    case .all: "No catalog matches"
    case .tracks: "No tracks in the catalog"
    case .albums: "No albums in the catalog"
    case .artists: "No artists in the catalog"
    }
}

func gapText(_ gap: FfiCatalogGap) -> String {
    let what =
        switch gap {
        case .tracks: "Tracks"
        case .albums: "Albums"
        case .artists: "Artists"
        case .tracksAlbums: "Tracks and albums"
        case .tracksArtists: "Tracks and artists"
        case .albumsArtists: "Albums and artists"
        }
    return what + " couldn’t be loaded."
}
