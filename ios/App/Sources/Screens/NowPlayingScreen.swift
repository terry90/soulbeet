import SoulbeetCore
import SwiftUI

/// Smaller while the music is paused.
func coverScale(isActive: Bool, reducesMotion: Bool) -> CGFloat { isActive || reducesMotion ? 1 : 0.73 }

struct NowPlayingScreen: View {
    /// The color of the cover.
    let tint: RGB?
    /// Opens a page behind this screen.
    let open: (Route) -> Void
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var textSize
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    @State private var isShowingQueue = false
    @State private var isShowingLyrics = false
    @State private var isShowingDevices = false

    var body: some View {
        let player = services.shown
        // The buttons to decide need room too.
        let isPick = player.currentSong.flatMap { services.edits.pick(for: $0) } != nil
        let lyrics = services.connection.settings.showsLyricsInPlayer ? services.lyrics.timed(for: player.currentSong?.id) : nil
        VStack(spacing: 0) {
            topBar
            GeometryReader { space in
                // The last buttons reach into the strip that iOS keeps free at the bottom. Not every iPhone has it.
                let strip = space.safeAreaInsets.bottom
                let bottom = strip > 0 ? max(8, strip - 14) : 8
                ScrollView {
                    VStack(spacing: 0) {
                        // The cover takes what is left. So it alone makes room for the lyrics, and nothing below moves.
                        VStack(spacing: 0) {
                            GeometryReader { room in
                                CoverView(
                                    id: player.currentSong?.coverArtId,
                                    side: max(0, min(room.size.width, room.size.height - 24)), corner: Corner.lg
                                )
                                .shadow(color: .black.opacity(0.35), radius: 16, y: 8)
                                .scaleEffect(coverScale(isActive: player.isActive, reducesMotion: reducesMotion))
                                .animation(.spring(duration: 0.45, bounce: 0.2), value: player.isActive)
                                .frame(width: room.size.width, height: room.size.height)
                            }
                            if let lyrics {
                                PlayerLyricsLine(lyrics: lyrics) { isShowingLyrics = true }
                                    .id(player.queue.current?.id).padding(.top, 8).padding(.bottom, 12).transition(.opacity)
                            }
                        }
                        .frame(minHeight: space.size.height * (textSize.isAccessibilitySize ? 0.3 : 0.25), maxHeight: .infinity)
                        if let song = player.currentSong { about(song) }
                        // A new song ends a drag that began in the one before.
                        ProgressBar { if let song = player.currentSong { tags(song) } }.id(player.queue.current?.id)
                            // Its line is in the middle of the room for the finger.
                            .padding(.top, -10).padding(.bottom, 10)
                        if let song = player.currentSong {
                            opinion(song, isPick: isPick)
                            // Another song starts with fresh buttons.
                            if isPick { DecisionRow(song: song).id(song.id).padding(.top, 8) }
                        }
                        controls.padding(.top, 12).padding(.bottom, 10)
                        pages
                    }
                    .padding(.horizontal, 24).padding(.top, 4).padding(.bottom, bottom)
                    .frame(maxWidth: .infinity, minHeight: space.size.height + strip)
                    .animation(reducesMotion ? nil : .easeInOut(duration: 0.3), value: lyrics == nil)
                }
                .scrollBounceBehavior(.basedOnSize)
                .ignoresSafeArea(.container, edges: .bottom)
            }
        }
        .background {
            ZStack {
                Palette.canvas
                if let tint { PanelGradient(tint: tint) }
            }
            .ignoresSafeArea()
        }
        .overlay(alignment: .bottom) { NoticeView(isInPlayer: true) }
        .onAppear { services.clips.leave() }
        .editQuestions(isInFront: !isShowingQueue && !isShowingLyrics && !isShowingDevices)
        .playlistForms(isInFront: !isShowingQueue && !isShowingLyrics && !isShowingDevices, opens: open)
        .songDetails(isInFront: !isShowingQueue && !isShowingLyrics && !isShowingDevices)
        .loadsLyrics()
        .presentationDragIndicator(.visible)
        .sheet(isPresented: $isShowingQueue) { QueueScreen() }
        .sheet(isPresented: $isShowingLyrics) { LyricsScreen() }
        .sheet(isPresented: $isShowingDevices) { DevicesScreen() }
        // Devices stays open, whatever becomes of the music.
        .onChange(of: services.showsPlayer || isShowingDevices) { _, isNeeded in if !isNeeded { dismiss() } }
    }

    private var topBar: some View {
        HStack(spacing: 0) {
            Button { dismiss() } label: {
                Image(systemName: "chevron.down").font(.system(size: 18, weight: .semibold)).frame(width: 48, height: 48)
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Close")
            Text(services.place.alone ?? "Now Playing").role(.small, weight: .semibold)
                .foregroundStyle(services.place.alone == nil ? Palette.textOnTint : Palette.green)
                .multilineTextAlignment(.center).lineLimit(2)
                .dynamicTypeSize(...DynamicTypeSize.xxLarge)
                .frame(maxWidth: .infinity)
                .accessibilityAddTraits(.isHeader)
            // As wide as the button, so that the text stays in the middle.
            Color.clear.frame(width: 48, height: 48).accessibilityHidden(true)
        }
        .padding(.horizontal, 12).padding(.top, 8)
    }

    private func about(_ song: FfiTrack) -> some View {
        // High enough to tap, with the two texts close together.
        VStack(alignment: .leading, spacing: 2) {
            Button { song.albumId.map { open(.album(id: $0)) } } label: {
                ScrollingText(song.title, role: .titleLarge).foregroundStyle(Palette.text)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .bottomLeading).contentShape(.rect)
            }
            .disabled(song.albumId == nil)
            .accessibilityHint("Opens the album")
            Button { song.artistId.map { open(.artist(id: $0, albumID: song.albumId)) } } label: {
                ScrollingText(song.artistName, role: .body).foregroundStyle(Palette.textDimmed)
                    .frame(maxWidth: .infinity, minHeight: 34, alignment: .topLeading).contentShape(.rect)
            }
            .disabled(song.artistId == nil)
            .accessibilityHint("Opens the artist")
        }
        .buttonStyle(.plain)
        .multilineTextAlignment(.leading)
        // Any larger, and the buttons would leave the screen.
        .dynamicTypeSize(...DynamicTypeSize.accessibility2)
    }

    private func tags(_ song: FfiTrack) -> some View {
        HStack(spacing: 6) {
            if let quality = services.quality {
                Tag(text: quality.text, color: Palette.textOnTint, fill: Palette.text.opacity(0.1))
                    .accessibilityLabel("Audio quality, \(quality.spoken)")
            }
            if services.downloads.songIDs.contains(song.id) {
                Tag(text: "DOWNLOADED", color: Palette.green, fill: Palette.greenSurface).accessibilityLabel("Downloaded")
            }
            if song.isDiscovery { DiscoveryLabel(song: song) }
        }
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }

    /// Favorite & Keep takes the place of the heart while a song waits for a decision.
    private func opinion(_ song: FfiTrack, isPick: Bool) -> some View {
        HStack(spacing: 0) {
            if isPick { Color.clear.frame(width: 48, height: 48).accessibilityHidden(true) } else { HeartButton(song: song) }
            Spacer(minLength: 0)
            RatingStars(song: song)
            Spacer(minLength: 0)
            ActionMenu {
                SongMenu(song: song, isInPlayer: true, open: open)
            } label: {
                Image(systemName: "ellipsis").font(.system(size: 20, weight: .medium)).foregroundStyle(Palette.textOnTint)
                    .frame(width: 48, height: 48).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("More for \(song.title)")
        }
        // Another device can play a song that this library does not have.
        .opacity(services.shown.isInLibrary(song.id) ? 1 : 0)
        .disabled(!services.shown.isInLibrary(song.id))
        .accessibilityHidden(!services.shown.isInLibrary(song.id))
        .padding(.horizontal, -12)
    }

    private var controls: some View {
        let player = services.shown
        let queue = player.queue
        return HStack(spacing: 0) {
            Button { player.setShuffled(!queue.isShuffled) } label: {
                Image(systemName: "shuffle").modeStyle(isOn: queue.isShuffled)
            }
            .accessibilityLabel("Shuffle")
            .accessibilityValue(queue.isShuffled ? "On" : "Off")
            Spacer(minLength: 0)
            Button { player.previous() } label: {
                Image(systemName: "backward.fill").font(.system(size: 26)).frame(width: 52, height: 52).contentShape(.rect)
            }
            .accessibilityLabel("Previous")
            Spacer(minLength: 0)
            Button { player.togglePlay() } label: {
                PlayCircle(isPlaying: player.isActive, size: 64, isLoading: player.state == .loading)
            }
            .accessibilityLabel(player.isActive ? "Pause" : "Play")
            .accessibilityValue(player.state == .loading ? "Loading" : "")
            Spacer(minLength: 0)
            Button { player.next() } label: {
                Image(systemName: "forward.fill").font(.system(size: 26)).frame(width: 52, height: 52).contentShape(.rect)
            }
            .accessibilityLabel("Next")
            Spacer(minLength: 0)
            Button { player.setRepeatMode(queue.repeatMode.following) } label: {
                Image(systemName: queue.repeatMode == .one ? "repeat.1" : "repeat").modeStyle(isOn: queue.repeatMode != .off)
            }
            .accessibilityLabel("Repeat")
            .accessibilityValue(queue.repeatMode.name)
        }
        .buttonStyle(.plain)
        .foregroundStyle(Palette.text)
        .padding(.horizontal, -8)
    }

    /// What opens over the player.
    private var pages: some View {
        let count = songCount(services.shown.queue.entries.count)
        let other = services.otherDeviceName
        return HStack(spacing: 0) {
            Button { isShowingDevices = true } label: {
                pageLabel(other ?? "Devices", icon: "hifispeaker.2", color: other == nil ? Palette.textOnTint : Palette.green)
            }
            .accessibilityLabel("Devices")
            .accessibilityValue(services.place.alone ?? other.map { "Playing on \($0)" } ?? "")
            Button { isShowingLyrics = true } label: { pageLabel("Lyrics", icon: "quote.bubble") }
            Button { isShowingQueue = true } label: {
                ViewThatFits(in: .horizontal) {
                    pageLabel("Queue", icon: "list.bullet", detail: count)
                    pageLabel("Queue", icon: "list.bullet")
                }
            }
            .accessibilityLabel("Queue")
            .accessibilityValue(count)
        }
        .buttonStyle(.plain)
        // Side by side, there is no room for more.
        .dynamicTypeSize(...DynamicTypeSize.accessibility2)
    }

    private func pageLabel(
        _ title: String, icon: String, detail: String? = nil, color: Color = Palette.textOnTint
    ) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon).font(.system(size: 15, weight: .medium))
            Text(title).role(.small, weight: .semibold)
            if let detail { Text(detail).role(.mono) }
        }
        .lineLimit(1)
        .foregroundStyle(color)
        .frame(maxWidth: .infinity, minHeight: 44)
        .contentShape(.rect)
    }
}

extension PlayQueue.RepeatMode {
    fileprivate var following: Self {
        switch self {
        case .off: .all
        case .all: .one
        case .one: .off
        }
    }

    fileprivate var name: LocalizedStringKey {
        switch self {
        case .off: "Off"
        case .all: "All"
        case .one: "This song"
        }
    }
}

extension Image {
    fileprivate func modeStyle(isOn: Bool) -> some View {
        font(.system(size: 20, weight: .medium))
            .foregroundStyle(isOn ? Palette.green : Palette.textOnTint)
            .frame(width: 48, height: 48)
            .background(isOn ? Palette.greenSurface : .clear, in: .circle)
            .contentShape(.rect)
    }
}
