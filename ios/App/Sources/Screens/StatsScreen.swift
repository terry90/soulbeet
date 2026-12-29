import SoulbeetCore
import SwiftUI

/// Counted on this phone, so it works without a connection.
struct StatsPage: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        Loaded(
            emptyText: "No Songs Yet", emptyIcon: "chart.bar", load: { StatsFigures(try await services.library.stats()) }, isEmpty: \.isEmpty
        ) { Figures(stats: $0) }
    }
}

private struct Figures: View {
    let stats: StatsFigures
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                let columns = Array(repeating: GridItem(.flexible(), spacing: 12, alignment: .top), count: size.isAccessibilitySize ? 1 : 2)
                LazyVGrid(columns: columns, spacing: 12) {
                    Figure(name: "Library", value: stats.songCount, line: stats.size, end: stats.length)
                    Figure(
                        name: "Rating Health", value: stats.ratedShare, line: stats.rated, end: stats.averageRating.map { "★ \($0)" },
                        endColor: Palette.gold, spokenEnd: stats.averageRating.map { "\($0) stars on average" })
                    Figure(name: "Total Plays", value: stats.plays, line: stats.topArtist.map { "Top: \($0)" } ?? "No plays yet")
                    Figure(name: "Genres", value: stats.genreCount.formatted(), line: stats.topGenre.map { "Top: \($0)" } ?? "No genres yet")
                }
                Block("Rating Distribution", none: nil) { bars(stats.ratings, Palette.gold) }
                Block("Top Genres", none: stats.genres.isEmpty ? "Your songs have no genres yet." : nil) { bars(stats.genres) }
                Block("Top Artists", none: stats.artists.isEmpty ? "Nothing was played yet." : nil) { bars(stats.artists) }
                Block("Most Played Songs", none: stats.songs.isEmpty ? "Nothing was played yet." : nil) {
                    ForEach(stats.songs, id: \.songId) { song in
                        Button { play(song) } label: { row(song) }.buttonStyle(.plain)
                    }
                }
            }
            .padding(16)
        }
    }

    private func bars(_ bars: [StatsFigures.Bar], _ color: Color = Palette.greenSolid) -> some View {
        ForEach(bars, id: \.name) { bar in
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(bar.name).foregroundStyle(Palette.text).lineLimit(1)
                    Spacer(minLength: 0)
                    Text(bar.said).foregroundStyle(Palette.textSecondary).fixedSize()
                }
                .role(.small)
                Capsule().fill(Palette.surfaceHighest).frame(height: 6)
                    .overlay(alignment: .leading) {
                        GeometryReader { space in Capsule().fill(color).frame(width: space.size.width * bar.share) }
                    }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(bar.name.replacing("★", with: "stars"))
            .accessibilityValue(bar.said)
        }
    }

    private func row(_ song: FfiPlayedSong) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(song.title).role(.body).foregroundStyle(Palette.text)
                Text(song.artist).role(.small).foregroundStyle(Palette.textSecondary)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
            Text(playCount(song.plays)).role(.small).foregroundStyle(Palette.textSecondary).fixedSize()
        }
        .frame(minHeight: 44)
        .contentShape(.rect)
    }

    /// The list goes on after the song.
    private func play(_ song: FfiPlayedSong) {
        Task {
            let songs = (try? await services.library.songs(ids: stats.songs.map(\.songId))) ?? []
            guard let index = songs.firstIndex(where: { $0.id == song.songId }) else {
                return services.player.tell("This song is no longer in your library.")
            }
            services.play(songs, at: index)
        }
    }
}

/// One number, with its name above and what it is made of below.
private struct Figure: View {
    let name: String
    let value: String
    let line: String
    var end: String?
    var endColor = Palette.textSecondary
    var spokenEnd: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(name).role(.small).foregroundStyle(Palette.textSecondary)
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 8) { number; Spacer(minLength: 0); detail }
                VStack(alignment: .leading, spacing: 2) { number; detail }
            }
            Text(line).role(.small).foregroundStyle(Palette.textSecondary).lineLimit(2, reservesSpace: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14)
        .card()
        .accessibilityElement(children: .combine)
    }

    private var number: some View { Text(value).role(.titleLarge).foregroundStyle(Palette.text).fixedSize() }
    @ViewBuilder private var detail: some View {
        if let end { Text(end).role(.small).foregroundStyle(endColor).fixedSize().accessibilityLabel(spokenEnd ?? end) }
    }
}

/// A list of numbers, or `none` while there is nothing to count.
private struct Block<Content: View>: View {
    let title: String
    let none: String?
    @ViewBuilder let content: Content

    init(_ title: String, none: String?, @ViewBuilder content: () -> Content) {
        (self.title, self.none) = (title, none)
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Heading(title)
            if let none { Text(none).role(.small).foregroundStyle(Palette.textSecondary) } else { content }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .card()
    }
}
