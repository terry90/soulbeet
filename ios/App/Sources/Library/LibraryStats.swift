import Foundation
import SoulbeetCore

extension FfiLibraryInsights {
    static let empty = FfiLibraryInsights(
        tracks: 0, albums: 0, artists: 0, durationSecs: 0, plays: 0, ratedTracks: 0, averageRating: 0, ratingDistribution: [], genres: [],
        topArtists: [], topSongs: [])
}

func playCount(_ count: UInt64) -> String { count == 1 ? "1 play" : "\(count.formatted()) plays" }

/// What the Stats page says about the library.
struct StatsFigures {
    struct Bar: Equatable {
        let name: String
        let count: UInt64
        let said: String
        /// How long the bar is, where the longest is 1.
        let share: Double
    }

    private static let most = 8
    private let insights: FfiLibraryInsights

    init(_ insights: FfiLibraryInsights) { self.insights = insights }

    var isEmpty: Bool { insights.tracks == 0 }

    var songCount: String { insights.tracks.formatted() }
    var size: String {
        (insights.albums == 1 ? "1 album" : "\(insights.albums.formatted()) albums") + " · "
            + (insights.artists == 1 ? "1 artist" : "\(insights.artists.formatted()) artists")
    }
    /// The two largest units.
    var length: String? {
        guard insights.durationSecs > 0 else { return nil }
        let minutes = max(1, insights.durationSecs / 60)
        let (days, hours) = (minutes / 1440, minutes / 60 % 24)
        let parts = days > 0 ? [(days, "d"), (hours, "hr")] : [(hours, "hr"), (minutes % 60, "min")]
        return parts.filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }.joined(separator: " ")
    }

    var ratedShare: String {
        (isEmpty ? 0 : Double(insights.ratedTracks) / Double(insights.tracks)).formatted(.percent.precision(.fractionLength(0)))
    }
    var rated: String {
        "\(insights.ratedTracks.formatted()) rated · \((insights.tracks - min(insights.ratedTracks, insights.tracks)).formatted()) unrated"
    }
    var averageRating: String? {
        insights.ratedTracks > 0 ? insights.averageRating.formatted(.number.precision(.fractionLength(1))) : nil
    }

    var plays: String { insights.plays.formatted() }
    var topArtist: String? { insights.topArtists.first?.name }
    var genreCount: Int { insights.genres.count }
    var topGenre: String? { insights.genres.first?.name }

    /// The core gives the songs with one star first.
    var ratings: [Bar] {
        let counts = insights.ratingDistribution.enumerated().reversed().map { ("\($0.offset + 1) ★", $0.element) }
        return bars(counts) { $0.formatted() }
    }
    var genres: [Bar] { bars(insights.genres.prefix(Self.most).map { ($0.name, $0.count) }) { $0.formatted() } }
    var artists: [Bar] { bars(insights.topArtists.prefix(Self.most).map { ($0.name, $0.count) }, playCount) }
    var songs: [FfiPlayedSong] { Array(insights.topSongs.prefix(Self.most)) }

    private func bars(_ counts: [(name: String, count: UInt64)], _ said: (UInt64) -> String) -> [Bar] {
        let longest = counts.map(\.count).max() ?? 0
        return counts.map { name, count in
            // The smallest number stays visible.
            let share = count == 0 ? 0 : max(0.02, Double(count) / Double(longest))
            return Bar(name: name, count: count, said: said(count), share: share)
        }
    }
}
