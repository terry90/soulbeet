import SwiftUI

/// The line that is sung, between the cover and the title. Opens all lyrics.
struct PlayerLyricsLine: View {
    let lyrics: Lyrics
    let open: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    @State private var current: Int?
    /// How far a moving line can be seen above and below its place.
    private static let fade: CGFloat = 24

    var body: some View {
        // Nobody sings before the first line, or where a line is empty.
        let words = current.map { lyrics.lines[$0].text } ?? ""
        Button(action: open) {
            // Always as high as two rows, so that nothing around it moves.
            Text("\n").role(.title, weight: .bold).hidden()
                .frame(maxWidth: .infinity)
                .overlay {
                    // The old and the new line move up together, like one strip.
                    ZStack {
                        twoRows(words.isEmpty ? "♪" : words)
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                            .padding(.vertical, Self.fade)
                            .id(current)
                            .transition(reducesMotion ? .opacity : .asymmetric(insertion: .move(edge: .bottom), removal: .move(edge: .top)))
                    }
                    .padding(.vertical, -Self.fade)
                }
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .animation(.easeInOut(duration: 0.3), value: current)
        // The words appear and vanish softly above and below the two rows.
        .padding(.vertical, Self.fade)
        .mask {
            VStack(spacing: 0) {
                LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom).frame(height: Self.fade)
                Color.black
                LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: Self.fade)
            }
        }
        .padding(.vertical, -Self.fade)
        .dynamicTypeSize(...DynamicTypeSize.accessibility2)
        .followsLyrics(lyrics, current: $current)
        .accessibilityLabel(words.isEmpty ? "Music" : words)
        .accessibilityHint("Opens the lyrics")
    }

    /// Leaves out the words that do not fit. A line limit would put dots there.
    private func twoRows(_ words: String) -> some View {
        let text = Text(words).role(.title, weight: .bold).foregroundStyle(Palette.text)
            .multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
        return ViewThatFits(in: .vertical) {
            text
            Color.clear.overlay(alignment: .topLeading) { text }.clipped()
        }
    }
}

extension View {
    /// Keeps `current` at the line that is sung.
    func followsLyrics(_ lyrics: Lyrics, current: Binding<Int?>) -> some View {
        modifier(LyricsClock(lyrics: lyrics, current: current))
    }

    /// Asks for the lyrics of the song that plays, again for the next song and when the network is back.
    func loadsLyrics() -> some View { modifier(LyricsLoader()) }
}

private struct LyricsLoader: ViewModifier {
    @Environment(AppServices.self) private var services

    private struct Request: Equatable {
        let songID: String?
        let isOnline: Bool
    }

    func body(content: Content) -> some View {
        let song = services.shown.currentSong
        content.task(id: Request(songID: song?.id, isOnline: services.connection.isOnline)) { await services.lyrics.show(song) }
    }
}

private struct LyricsClock: ViewModifier {
    let lyrics: Lyrics
    @Binding var current: Int?
    @Environment(AppServices.self) private var services
    @Environment(\.scenePhase) private var scene

    private struct Clock: Equatable {
        let isRunning: Bool
        let position: Double
    }

    func body(content: Content) -> some View {
        let player = services.shown
        // The player tells its place only twice a second, and at once after a jump.
        content.task(id: Clock(isRunning: player.state == .playing && scene != .background, position: player.position)) {
            repeat {
                let line = lyrics.current(at: player.exactPosition)
                if line != current { current = line }
                do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
            } while player.state == .playing && scene != .background
        }
    }
}
