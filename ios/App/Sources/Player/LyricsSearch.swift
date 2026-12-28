import Foundation
import Observation
import SoulbeetCore

/// One search for the lyrics of a song. It belongs to that song, also when another one plays meanwhile.
@MainActor
@Observable
final class LyricsSearch: Identifiable {
    enum State: Equatable {
        case idle, searching, nothing
        case found([FoundLyrics])
        case failed(String)
    }

    let song: FfiTrack
    var title: String
    var artist: String
    private(set) var state = State.idle
    @ObservationIgnored private var turn = 0
    private let server: Lrclib
    private let connection: Connection

    init(song: FfiTrack, server: Lrclib, connection: Connection) {
        self.song = song
        self.server = server
        self.connection = connection
        title = searchTitle(song.title)
        artist = song.artistName
    }

    func search() async {
        turn += 1
        let turn = turn
        let title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let artist = artist.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty else { return state = .idle }
        guard connection.isOnline else { return state = .failed("Go online to search LRCLIB.") }
        state = .searching
        do {
            var found = try await server.search(title: title, artist: artist)
            if found.isEmpty, turn == self.turn, let first = firstArtist(of: artist) {
                found = try await server.search(title: title, artist: first)
            }
            guard turn == self.turn else { return }
            let list = closest(found, to: Double(song.durationSecs))
            state = list.isEmpty ? .nothing : .found(list)
        } catch {
            guard turn == self.turn, !Task.isCancelled else { return }
            state = .failed(plainText(error))
        }
    }
}

/// Without the guests, who are written in many ways.
func searchTitle(_ title: String) -> String {
    let short = title
        .replacing(/\s*[(\[](?:feat\.?|ft\.?|featuring|with)\s[^)\]]*[)\]]/.ignoresCase(), with: "")
        .replacing(/\s+(?:feat\.?|ft\.?|featuring)\s.*$/.ignoresCase(), with: "")
        .trimmingCharacters(in: .whitespaces)
    return short.isEmpty ? title : short
}

/// Nil for a single artist.
func firstArtist(of artists: String) -> String? {
    guard let end = artists.firstMatch(of: /\s*[,;•]|\s+(?:&|and|x|with|feat\.?|ft\.?|featuring)\s/.ignoresCase()) else { return nil }
    let first = String(artists[..<end.range.lowerBound])
    return first.isEmpty ? nil : first
}

/// The same lyrics once. Other lengths can mean another version, where the times do not fit.
func closest(_ found: [FoundLyrics], to seconds: Double) -> [FoundLyrics] {
    func distance(_ one: FoundLyrics) -> Double { one.seconds.map { abs($0 - seconds).rounded() } ?? .infinity }
    let sorted = found.enumerated().sorted { a, b in
        let (left, right) = (distance(a.element), distance(b.element))
        if left != right { return left < right }
        if a.element.lyrics.isTimed != b.element.lyrics.isTimed { return a.element.lyrics.isTimed }
        return a.offset < b.offset
    }
    var seen: Set<String> = []
    return sorted.map(\.element).filter { seen.insert($0.text.trimmingCharacters(in: .whitespacesAndNewlines)).inserted }
}
