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
func slotLabel(_ slot: CatalogSlot, title: String, isSong: Bool, sign: PlayDisc.Sign = .play) -> String {
    switch slot {
    case .get: isSong ? "Download and play \(title)" : "Download \(title)"
    case .getting(let percent?, isOld: false): "Downloading \(title), \(percent)%"
    case .getting: "Downloading \(title)"
    case .choose: "Choose a source for \(title)"
    case .failed: "Try again to download \(title)"
    case .inTransfers: "View transfer of \(title)"
    case .ready: "\(sign.word) \(title)"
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

/// What VoiceOver says of the button for a preview.
func clipLabel(_ state: FfiRowClip, _ phase: FfiClipPhase, title: String) -> String {
    guard phase == .idle else { return "Stop preview of \(title)" }
    return state == .none ? "No preview for \(title)" : "Preview \(title)"
}

/// Stands in the place of the artist while such a preview is heard.
func clipNotice(_ edition: String) -> String { "Other edition: \(edition)" }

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

/// What tells this edition of an album from the others. The day says more than the year that stands with the kind of release.
func editionFacts(_ album: FfiOnlineAlbumMatch, locale: Locale = .current) -> [String] {
    let day = album.releaseDate.flatMap { $0.count > 4 ? releaseDay($0, locale: locale) : nil }
    return [album.edition, album.format, countryText(album.country, locale: locale), day].compactMap { $0?.unlessBlank }
}

/// One line for each edition. The barcode is there only where nothing else tells two of them apart.
func editionLines(_ editions: [Edition], locale: Locale = .current) -> [String] {
    let lines = editions.map { edition in
        let day = releaseDay(edition.date, locale: locale) ?? edition.year
        return ([day, countryText(edition.country, locale: locale), edition.format].compactMap { $0?.unlessBlank }
            + [edition.trackCount == 1 ? "1 track" : "\(edition.trackCount) tracks"]).joined(separator: " · ")
    }
    var looks: [[String?]: Int] = [:]
    for (edition, line) in zip(editions, lines) { looks[[edition.title, edition.disambiguation, line], default: 0] += 1 }
    return zip(editions, lines).map { edition, line in
        guard looks[[edition.title, edition.disambiguation, line]] ?? 0 > 1, let barcode = edition.barcode?.unlessBlank else { return line }
        return "\(line) · Barcode \(barcode)"
    }
}

/// As much of a date like 2009-05-10 as is known.
func releaseDay(_ date: String?, locale: Locale = .current) -> String? {
    let parts = (date ?? "").split(separator: "-").map { Int($0) ?? 0 }
    guard let year = parts.first, year > 0 else { return nil }
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = .gmt
    let day = DateComponents(
        calendar: calendar, year: year, month: parts.count > 1 ? parts[1] : 1, day: parts.count > 2 ? parts[2] : 1)
    var style = Date.FormatStyle(locale: locale, calendar: calendar, timeZone: .gmt).year()
    guard parts.count > 1, day.isValidDate, let date = day.date else { return String(year) }
    style = style.month(.abbreviated)
    return date.formatted(parts.count > 2 ? style.day() : style)
}

/// The catalog also has some that are no country of today.
func countryText(_ code: String?, locale: Locale = .current) -> String? {
    guard let code = code?.unlessBlank?.uppercased() else { return nil }
    let others = [
        "XW": "Worldwide", "XE": "Europe", "XG": "East Germany", "XC": "Czechoslovakia", "SU": "Soviet Union", "YU": "Yugoslavia",
        "CS": "Serbia and Montenegro",
    ]
    return others[code] ?? locale.localizedString(forRegionCode: code) ?? code
}

/// The songs of one disc, with the numbers that are printed on it.
struct AlbumDisc: Identifiable {
    struct Song {
        let number: Int
        let song: FfiOnlineTrackMatch
    }

    let id: UInt32
    var songs: [Song] = []
}

/// In the order of the catalog. One that knows no discs has them all on the first.
func albumDiscs(_ songs: [FfiOnlineTrackMatch]) -> [AlbumDisc] {
    var discs: [AlbumDisc] = []
    for song in songs {
        let id = song.disc ?? 1
        let place = discs.firstIndex { $0.id == id } ?? discs.endIndex
        if place == discs.endIndex { discs.append(AlbumDisc(id: id)) }
        discs[place].songs.append(.init(number: song.position.map(Int.init) ?? discs[place].songs.count + 1, song: song))
    }
    return discs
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

func headingText(_ kind: FfiCatalogSection) -> String {
    switch kind {
    case .tracks: "Tracks"
    case .albums: "Albums"
    case .artists: "Artists"
    }
}

func pendingText(_ kind: FfiCatalogSection) -> String {
    switch kind {
    case .tracks: "Looking for tracks"
    case .albums: "Looking for albums"
    case .artists: "Looking for artists"
    }
}

/// A row of a list that others can join. It stays the same row, wherever it stands.
struct Named<Row>: Identifiable {
    let id: String
    let row: Row
}

/// The same name twice makes two rows.
func named<Row>(_ rows: [Row], by name: (Row) -> String) -> [Named<Row>] {
    var seen: [String: Int] = [:]
    return rows.map { row in
        let name = name(row)
        let before = seen[name, default: 0]
        seen[name] = before + 1
        return Named(id: before == 0 ? name : "\(name) \(before)", row: row)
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
