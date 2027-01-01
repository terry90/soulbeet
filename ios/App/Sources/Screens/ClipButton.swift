import SoulbeetCore
import SwiftUI

/// Lets a song that is not in the library be heard for half a minute. It is always there, and dimmed while it can do nothing.
struct ClipButton: View {
    /// Nil when the catalog cannot name the song.
    let key: String?
    let title: String
    let page: PageClips
    @Environment(AppServices.self) private var services

    var body: some View {
        let clips = services.clips
        let (state, phase) = (page.state(of: key), clips.phase(of: key))
        let isUseless = phase == .idle && state != .ready
        let edition = phase == .idle ? key.flatMap { page.clip($0)?.otherEdition() } : clips.edition(of: key)
        Button {
            if let key { clips.press(key, page.clip(key)) }
        } label: {
            ClipFace(phase: phase, part: { clips.part }).frame(width: 44, height: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .opacity(isUseless ? 0.4 : 1)
        .disabled(isUseless)
        .accessibilityLabel(clipLabel(state, phase, title: title))
        .accessibilityValue(edition.map(clipNotice) ?? "")
    }
}

private struct ClipFace: View {
    let phase: FfiClipPhase
    let part: () -> Double
    @Environment(\.accessibilityReduceMotion) private var reducesMotion

    var body: some View {
        ZStack {
            Circle().stroke(Palette.textMuted.opacity(phase == .idle ? 1 : 0.4), lineWidth: 2)
            ring.tint(Palette.green)
            // A triangle looks off when it stands in the exact middle.
            Image(systemName: phase == .idle ? "play.fill" : "stop.fill").font(.system(size: 12))
                .foregroundStyle(phase == .idle ? Palette.textSecondary : Palette.text)
                .offset(x: phase == .idle ? 1 : 0)
        }
        .padding(1) // Keep both 2 pt strokes inside the same diameter as the full-song button.
        .frame(width: 28, height: 28)
    }

    @ViewBuilder private var ring: some View {
        switch phase {
        case .idle, .starting: EmptyView()
        case .busy where reducesMotion: Arc(part: 0.25, width: 2)
        case .busy:
            TimelineView(.animation) { time in
                let turn = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1)
                Arc(part: 0.25, width: 2).rotationEffect(.degrees(turn * 360))
            }
        case .playing where reducesMotion: Arc(part: 1, width: 2)
        case .playing: TimelineView(.animation(minimumInterval: 0.1)) { _ in Arc(part: part(), width: 2) }
        }
    }
}

extension View {
    /// Previews for the songs of a page. Its rows show the buttons.
    func clips(of songs: [FfiOnlineTrackMatch], words: String? = nil, isSettled: Bool, isCovered: Bool = false) -> some View {
        modifier(ClipPage(songs: songs, words: words, isSettled: isSettled, isCovered: isCovered))
    }

    /// Tells the page that this row can be seen. Nil for a song that needs no preview.
    func clipRow(_ key: String?, on page: PageClips?) -> some View {
        onAppear { if let key { page?.row(key, isSeen: true) } }
            .onDisappear { if let key { page?.row(key, isSeen: false) } }
            .onChange(of: key) { old, new in
                if let old { page?.row(old, isSeen: false) }
                if let new { page?.row(new, isSeen: true) }
            }
    }
}

private struct ClipPage: ViewModifier {
    let songs: [FfiOnlineTrackMatch]
    let words: String?
    let isSettled: Bool
    let isCovered: Bool
    @Environment(AppServices.self) private var services
    @State private var page = PageClips()
    @State private var isInFront = false

    func body(content: Content) -> some View {
        let clips = services.clips
        let sight = PageClips.Sight(
            keys: songs.filter { services.requests.slot(of: $0) != .ready }.compactMap(\.key), words: words,
            isSettled: isSettled, isOnline: services.connection.isOnline, isShown: isInFront && !isCovered && clips.isOffered)
        content
            .environment(page)
            .onAppear {
                page.find = { await clips.find($0) }
                isInFront = true
            }
            .onDisappear { isInFront = false }
            .onChange(of: sight, initial: true) {
                page.look(at: sight)
                if isInFront { clips.keep(isCovered ? [] : sight.keys) }
            }
    }
}
