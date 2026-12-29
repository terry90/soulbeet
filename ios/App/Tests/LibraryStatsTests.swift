import SoulbeetCore
import Testing

@testable import Soulbeet

extension FfiLibraryInsights {
    /// Ten songs, of which six are rated.
    static func fake(
        tracks: UInt64 = 10, rated: UInt64 = 6, average: Double = 3.54, ratings: [UInt64] = [1, 0, 2, 0, 3], seconds: UInt64 = 90_000,
        plays: UInt64 = 1234
    ) -> FfiLibraryInsights {
        FfiLibraryInsights(
            tracks: tracks, albums: 1, artists: 2, durationSecs: seconds, plays: plays, ratedTracks: rated, averageRating: average,
            ratingDistribution: ratings, genres: [FfiCounted(name: "Rock", count: 8), FfiCounted(name: "Jazz", count: 2)],
            topArtists: [FfiCounted(name: "Static Harbor", count: 1000), FfiCounted(name: "Ann", count: 1)],
            topSongs: [
                FfiPlayedSong(songId: "s2", title: "Tide", artist: "Ann", plays: 9), FfiPlayedSong(songId: "s1", title: "Sea", artist: "Bo", plays: 1),
            ])
    }
}

@MainActor
struct LibraryStatsTests {
    @Test func ratingsRunFromFiveToOne() {
        let figures = StatsFigures(.fake())
        #expect(figures.ratings.map(\.name) == ["5 ★", "4 ★", "3 ★", "2 ★", "1 ★"])
        #expect(figures.ratings.map(\.count) == [3, 0, 2, 0, 1])
        #expect(figures.ratings.first?.share == 1 && figures.ratings.last.map { abs($0.share - 1.0 / 3) < 0.001 } == true)
    }

    @Test func sharesAreOfAllSongs() {
        let figures = StatsFigures(.fake())
        #expect(figures.ratedShare == "60%" && figures.averageRating == "3.5" && figures.rated == "6 rated · 4 unrated")
        #expect(figures.size == "1 album · 2 artists")
    }

    @Test func nothingRatedHasNoAverage() {
        let figures = StatsFigures(.fake(rated: 0, average: 0, ratings: [0, 0, 0, 0, 0]))
        #expect(figures.averageRating == nil && figures.ratedShare == "0%" && figures.ratings.allSatisfy { $0.share == 0 })
    }

    @Test func anEmptyLibraryHasNoFigures() {
        let figures = StatsFigures(.empty)
        #expect(figures.isEmpty && figures.ratedShare == "0%" && figures.length == nil && figures.ratings.isEmpty)
        #expect(!StatsFigures(.fake()).isEmpty)
    }

    @Test(arguments: [
        (0, nil), (40, "1 min"), (2_880, "48 min"), (9_000, "2 hr 30 min"), (90_000, "1 d 1 hr"), (172_800, "2 d"), (864_100, "10 d"),
    ] as [(UInt64, String?)])
    func longLengthsAreInDays(seconds: UInt64, text: String?) {
        #expect(StatsFigures(.fake(seconds: seconds)).length == text)
    }

    @Test func barsAreMeasuredByTheLongest() {
        let figures = StatsFigures(.fake())
        #expect(figures.genres.map(\.share) == [1, 0.25] && figures.artists.map(\.said) == ["1,000 plays", "1 play"])
        // The smallest stays visible.
        #expect(figures.artists.last?.share == 0.02)
        #expect(figures.songs.map(\.songId) == ["s2", "s1"])
    }

    @Test func onlyTheFirstEightAreShown() {
        var many = FfiLibraryInsights.fake()
        many.genres = (0..<20).map { FfiCounted(name: "Genre \($0)", count: UInt64(20 - $0)) }
        let figures = StatsFigures(many)
        #expect(figures.genres.count == 8 && figures.genreCount == 20)
    }

    @Test func theLibraryCounts() async throws {
        let core = FakeCore()
        core.answers.insights = .fake()
        let library = LibraryStore { core }
        #expect(try await library.stats().tracks == 10)
        #expect(try await LibraryStore { nil }.stats().tracks == 0)
    }
}
