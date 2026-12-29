import SoulbeetCore
import SwiftUI

/// Over the player.
struct LyricsScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var search: LyricsSearch?

    private struct Request: Equatable {
        let songID: String?
        let isOnline: Bool
    }

    var body: some View {
        let song = services.shown.currentSong
        NavigationStack {
            Group {
                switch services.lyrics.state(of: song?.id) {
                case .loading: ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                case .found(let lyrics):
                    // Another song starts at its first line.
                    if lyrics.isTimed { TimedLyrics(lyrics: lyrics).id(song?.id) } else { PlainLyrics(lyrics: lyrics).id(song?.id) }
                case .missing:
                    Message(title: "No Lyrics Found", icon: "quote.bubble", text: "Your server found none that match this song.") {
                        VStack(spacing: 8) {
                            Button("Search LRCLIB", action: openSearch).buttonStyle(FilledButton())
                            Button { Task { await services.lyrics.retry() } } label: {
                                Text("Try Again").role(.body, weight: .semibold).foregroundStyle(Palette.green)
                                    .padding(.horizontal, 20).frame(minHeight: 44).contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                case .failed(let text):
                    Message(title: "Could Not Load Lyrics", icon: "exclamationmark.triangle", text: text) {
                        Button("Try Again") { Task { await services.lyrics.retry() } }.buttonStyle(FilledButton())
                    }
                }
            }
            .pinnedAtTop { if let song { header(song) } }
            .pageTop("Lyrics", .sheet) {
                if services.lyrics.isPicked {
                    ActionMenu("Lyrics Options", systemImage: "ellipsis") {
                        Button("Choose Other Lyrics", systemImage: "magnifyingglass", action: openSearch)
                        Button("Remove Lyrics", systemImage: "trash", role: .destructive) {
                            Task { await services.lyrics.removePicked() }
                        }
                    }
                }
                Button("Close", systemImage: "xmark") { dismiss() }
            }
        }
        .task(id: Request(songID: song?.id, isOnline: services.connection.isOnline)) { await services.lyrics.show(song) }
        .onChange(of: song == nil) { if song == nil { dismiss() } }
        .sheet(item: $search) { LyricsSearchScreen(search: $0) }
    }

    private func openSearch() {
        guard let song = services.shown.currentSong else { return }
        search = LyricsSearch(song: song, server: Lrclib(), connection: services.connection)
    }

    private func header(_ song: FfiTrack) -> some View {
        HStack(spacing: 12) {
            CoverView(id: song.coverArtId, side: 48)
            VStack(alignment: .leading, spacing: 2) {
                Text(song.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                Text(song.artistName).role(.small).foregroundStyle(Palette.textSecondary)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .combine)
    }
}

struct PlainLyrics: View {
    let lyrics: Lyrics

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 10) {
                ForEach(lyrics.lines.indices, id: \.self) { Text(lyrics.lines[$0].text).role(.title).foregroundStyle(Palette.text) }
            }
            .padding(.horizontal, 24).padding(.vertical, 24)
        }
    }
}

/// Follows the song, unless a finger scrolled a moment ago.
private struct TimedLyrics: View {
    let lyrics: Lyrics
    @Environment(AppServices.self) private var services
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    @Environment(\.scenePhase) private var scene
    @State private var current: Int?
    @State private var isFollowing = true
    @State private var scrolling = ScrollPhase.idle

    private struct Clock: Equatable {
        let isRunning: Bool
        let position: Double
    }

    private struct Target: Equatable {
        let line: Int?
        let isFollowing: Bool
    }

    var body: some View {
        let player = services.shown
        GeometryReader { space in
            ScrollViewReader { reader in
                ScrollView {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(lyrics.lines.indices, id: \.self) { line($0) }
                    }
                    // So that the last line reaches the middle, too.
                    .padding(.horizontal, 24).padding(.top, 16).padding(.bottom, space.size.height / 2)
                }
                .onScrollPhaseChange { _, new in
                    scrolling = new
                    if new == .interacting { isFollowing = false }
                }
                .onChange(of: Target(line: current, isFollowing: isFollowing)) { old, new in
                    guard new.isFollowing else { return }
                    withAnimation(reducesMotion ? nil : .easeInOut(duration: 0.35)) { reader.scrollTo(new.line ?? 0, anchor: .center) }
                }
                .onAppear {
                    current = lyrics.current(at: player.exactPosition)
                    reader.scrollTo(current ?? 0, anchor: .center)
                }
            }
        }
        .task(id: scrolling) {
            guard scrolling == .idle, !isFollowing else { return }
            do { try await Task.sleep(for: .seconds(4)) } catch { return }
            isFollowing = true
        }
        // The player tells its place only twice a second, and at once after a jump.
        .task(id: Clock(isRunning: player.state == .playing && scene != .background, position: player.position)) {
            repeat {
                let line = lyrics.current(at: player.exactPosition)
                if line != current { current = line }
                do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
            } while player.state == .playing && scene != .background
        }
    }

    private func line(_ index: Int) -> some View {
        let line = lyrics.lines[index]
        return Button {
            guard let start = line.start else { return }
            services.shown.seek(to: start)
            current = index
            isFollowing = true
        } label: {
            LyricsLine(text: line.text.isEmpty ? "♪" : line.text, isCurrent: index == current)
        }
        .buttonStyle(.plain)
        .id(index)
        .accessibilityLabel(line.text.isEmpty ? "Music" : line.text)
        .accessibilityHint(line.start == nil ? "" : "Plays from here")
        .accessibilityAddTraits(index == current ? .isSelected : [])
    }
}

struct LyricsLine: View {
    let text: String
    let isCurrent: Bool
    @Environment(\.accessibilityReduceMotion) private var reducesMotion

    var body: some View {
        Text(text).role(.title)
            .foregroundStyle(isCurrent ? Palette.text : Palette.textMuted)
            .animation(reducesMotion ? nil : .easeOut(duration: 0.2), value: isCurrent)
            .multilineTextAlignment(.leading)
            // Room around the text, not a smallest height: that would leave none where a line wraps.
            .padding(.vertical, 11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(.rect)
    }
}
