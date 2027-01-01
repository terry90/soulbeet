import SoulbeetCore
import SwiftUI

struct PlayPauseButton: View {
    let size: PlayDisc.Size
    @Environment(AppServices.self) private var services

    var body: some View {
        let player = services.shown
        Button { player.togglePlay() } label: {
            PlayDisc(size: size, sign: player.sign).frame(minWidth: 44, minHeight: 44).contentShape(.rect)
        }
        .accessibilityLabel(player.sign.word)
        .accessibilityValue(player.state == .loading ? "Loading" : "")
    }
}

private struct Record: View {
    let playing: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        GeometryReader { bounds in
            Circle()
                .fill(AngularGradient(colors: [.black, .gray.opacity(0.8), .black, .gray.opacity(0.8), .black], center: .center))
                .overlay { Circle().strokeBorder(.white.opacity(0.3)) }
                .overlay { Circle().fill(Palette.greenSolid).scaleEffect(0.36) }
                .offset(x: bounds.size.width * (reduced || playing ? 0.54 : 0.4))
                .animation(reduced ? nil : .easeOut(duration: playing ? 0.21 : 0.17), value: playing)
        }
        .accessibilityHidden(true)
    }
}

/// The song that plays and its buttons, for the bars of both looks.
struct PlayerRow: View {
    let coverSide: CGFloat
    /// Only the song and its play button, between the circles of the shrunk bar.
    var isShort = false
    let open: () -> Void
    @Environment(AppServices.self) private var services

    var body: some View {
        let player = services.shown
        if player.queue.current == nil { nothing } else { row(player) }
    }

    /// Music plays elsewhere, or could.
    private var nothing: some View {
        let isPlaying = services.playingElsewhere != nil
        let line = isPlaying ? "Playing on \(services.otherDeviceName ?? "")" : services.place.line
        return Button(action: open) {
            HStack(spacing: 10) {
                Image(systemName: "hifispeaker.2").font(.system(size: 17, weight: .medium)).frame(width: coverSide, height: coverSide)
                Text(line).role(.body, weight: .semibold).lineLimit(1)
                Spacer(minLength: 0)
            }
            .foregroundStyle(isPlaying ? Palette.green : Palette.text)
            .frame(minHeight: 44)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityHint("Opens Devices")
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }

    /// Instead of the artist.
    private var place: String? {
        if case .on(let speaker) = services.cast.state, services.mover.open == nil, services.remote.device == nil {
            return "On \(shortName(speaker.name))"
        }
        // Over AirPlay or Bluetooth, the artist stays.
        if services.mover.open == nil, services.remote.device == nil, services.cast.state == .none { return nil }
        guard let device = services.remote.device, services.mover.open == nil, !services.remote.isAway else { return services.place.alone }
        return "On \(shortName(device.name))"
    }

    private func row(_ player: any ShownPlayer) -> some View {
        HStack(spacing: 0) {
            Button(action: open) {
                HStack(spacing: 10) {
                    CoverView(id: player.currentSong?.coverArtId, side: coverSide)
                        .background { if !isShort { Record(playing: player.isActive) } }
                        .padding(.trailing, isShort ? 0 : coverSide * 0.5)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(player.currentSong?.title ?? "").role(.body, weight: .semibold).foregroundStyle(Palette.text)
                        Text(place ?? player.currentSong?.artistName ?? "").role(.small)
                            .foregroundStyle(place == nil ? Palette.textOnTint : Palette.green)
                    }
                    .lineLimit(1)
                    Spacer(minLength: 0)
                }
                .frame(minHeight: 44)
                .contentShape(.rect)
            }
            .accessibilityElement(children: .combine)
            .accessibilityHint("Opens Now Playing")
            if !isShort, let song = player.currentSong, player.isInLibrary(song.id) { HeartButton(song: song, size: 20) }
            PlayPauseButton(size: .mini)
            if isShort {
            } else if let song = player.currentSong, services.edits.pick(for: song) != nil {
                // Every song starts its own wait, so that two quick taps drop one song only.
                DropButton(song: song).id(song.id)
            } else {
                Button { player.next() } label: {
                    Image(systemName: "forward.fill").font(.system(size: 18)).frame(width: 44, height: 44).contentShape(.rect)
                }
                .accessibilityLabel("Next")
            }
        }
        .buttonStyle(.plain)
        .foregroundStyle(Palette.text)
        // The bar has a fixed height.
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }
}

private struct GlassPlayer: View {
    var isShort = false
    let open: () -> Void

    var body: some View {
        PlayerRow(coverSide: isShort ? 28 : 32, isShort: isShort, open: open)
            .padding(.leading, isShort ? 10 : 14).padding(.trailing, isShort ? 4 : 10)
    }
}

/// In the bar that iOS keeps above its tabs, or between them while they are shrunk.
@available(iOS 26, *)
private struct AccessoryPlayer: View {
    let open: () -> Void
    @Environment(\.tabViewBottomAccessoryPlacement) private var placement
    var body: some View { GlassPlayer(isShort: placement == .inline, open: open) }
}

/// What the player wants to say. VoiceOver reads it from `MainScreen`.
struct NoticeView: View {
    var isInPlayer = false
    @Environment(AppServices.self) private var services

    var body: some View {
        ZStack {
            // Undo is there for a short time only, so it comes first.
            if let leaving = services.deleting.leaving {
                undoable(leavingText(leaving)) { services.deleting.undo() }
            } else if let song = services.edits.dropped {
                undoable(droppedText(song)) { services.edits.undoDrop() }
            } else if let count = services.player.cleared {
                undoable(clearedText(count)) { services.player.undoClear() }
            } else if let notice = services.notice(inPlayer: isInPlayer) {
                Text(notice).noticeStyle()
            }
        }
        .animation(.default, value: services.notice(inPlayer: isInPlayer))
        .animation(.default, value: services.deleting.leaving)
        .animation(.default, value: services.edits.dropped?.id)
        .animation(.default, value: services.player.cleared)
    }

    private func undoable(_ text: String, undo: @escaping () -> Void) -> some View {
        HStack(spacing: 16) {
            Text(text)
            Button("Undo", action: undo).role(.body, weight: .bold)
        }
        .noticeStyle()
    }
}

func droppedText(_ song: FfiTrack) -> String { "Dropped “\(song.title)”." }
func clearedText(_ count: Int) -> String { "\(count == 1 ? "1 song" : "\(count) songs") cleared." }

extension View {
    fileprivate func noticeStyle() -> some View {
        role(.body)
            .multilineTextAlignment(.center)
            .padding(.horizontal, 16).padding(.vertical, 10)
            .card(Palette.surfaceHighest, corner: Corner.lg)
            .padding(.horizontal, 16).padding(.bottom, 8)
            .transition(.opacity)
    }

    /// Notices, and what the look needs above or in the place of iOS's tabs.
    func aboveTabs(tint: RGB?, open: @escaping () -> Void) -> some View { modifier(AboveTabs(tint: tint, open: open)) }

    /// iOS has a place for the player above its own tabs since version 26.1.
    @ViewBuilder
    func miniPlayer(isShown: Bool, open: @escaping () -> Void) -> some View {
        if #available(iOS 26.1, *) {
            tabViewBottomAccessory(isEnabled: isShown) { AccessoryPlayer(open: open) }
        } else {
            self
        }
    }
}

extension EnvironmentValues {
    /// What the app's own bar covers at the bottom. A page in a `NavigationStack` does not learn it from around the stack.
    @Entry var bottomRoom: CGFloat = 0
}

private struct AboveTabs: ViewModifier {
    let tint: RGB?
    let open: () -> Void
    @Environment(AppServices.self) private var services
    @State private var isTyping = false
    @State private var barHeight: CGFloat = 0

    func body(content: Content) -> some View {
        let isClassic = services.connection.settings.look == .classic
        content
            .toolbarVisibility(isClassic ? .hidden : .automatic, for: .tabBar)
            .environment(\.bottomRoom, barHeight)
            .overlay(alignment: .bottom) {
                VStack(spacing: 0) {
                    NoticeView()
                    VStack(spacing: 0) {
                        if isClassic {
                            // As with iOS's tabs, the keyboard covers it.
                            if !isTyping { BottomPanel(tint: tint, open: open) }
                        } else if #available(iOS 26.1, *) {
                        } else if #available(iOS 26, *), services.showsPlayer {
                            GlassPlayer(open: open).padding(.vertical, 2).glassEffect(.regular, in: .capsule)
                                .padding(.horizontal, 20).padding(.bottom, 8)
                        }
                    }
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { barHeight = $0 }
                }
                // VoiceOver reads the page first.
                .accessibilityElement(children: .contain)
                .accessibilitySortPriority(-1)
            }
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in isTyping = true }
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in isTyping = false }
    }
}
