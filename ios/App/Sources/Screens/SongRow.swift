import SoulbeetCore
import SwiftUI

struct CoverView: View {
    let id: String?
    let side: CGFloat
    var icon = "music.note"
    var corner: CGFloat?
    var mixSlug: String?
    var mixActive = false

    @Environment(AppServices.self) private var services
    @Environment(\.displayScale) private var scale
    @State private var image: UIImage?

    private struct Request: Equatable {
        let id: String?
        let side: CGFloat
        let sync: Date?
    }

    var body: some View {
        let art = MixIllustration(slug: mixSlug, active: mixActive)
        ZStack {
            if let art {
                art
            } else if let image {
                Image(uiImage: image).resizable().scaledToFill()
            } else {
                Rectangle().fill(Palette.surfaceHighest)
                Image(systemName: icon).font(.system(size: side * 0.35)).foregroundStyle(Palette.textMuted)
            }
        }
        .frame(width: side, height: side)
        .clipShape(.rect(cornerRadius: corner ?? (side < 64 ? Corner.xs : Corner.md)))
        .accessibilityHidden(true)
        .task(id: Request(id: art == nil ? id : nil, side: side, sync: services.sync.lastSync)) {
            guard art == nil else { return }
            let new = await services.artwork.image(id: id, points: side, scale: scale)
            if !Task.isCancelled { image = new }
        }
    }
}

struct SongRow: View {
    enum Lead: Equatable {
        case cover
        case number(Int64?)
    }

    let song: FfiTrack
    var lead = Lead.cover
    /// Nil: whether this song plays now.
    var isCurrent: Bool?
    var hasMenu = true
    /// A play button of its own, in lists that also show music that is not in the library.
    var hasDisc = false
    /// Below the artist, for example why Endless added the song.
    var note: String?
    /// In a list of songs that wait for a decision: Drop and Keep. With large text, they stand below the row.
    var decides = false
    /// Takes the song out of the playlist on the screen.
    var remove: (() -> Void)?
    let play: () -> Void
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        let isDimmed = services.isOutOfReach(song)
        let isCurrent = isCurrent ?? (services.shown.currentSong?.id == song.id)
        HStack(spacing: 0) {
            Button(action: play) { content }
                .buttonStyle(.plain)
                .foregroundStyle(isCurrent ? Palette.green : Palette.text)
                .opacity(isDimmed ? 0.4 : 1)
                .accessibilityElement(children: .combine)
                .accessibilityHint(isDimmed ? "Not on your iPhone" : "")
                .accessibilityAddTraits(isCurrent ? .isSelected : [])
            if decides, !textSize.isAccessibilitySize { DecisionCircles(song: song) }
            if hasDisc { disc.opacity(isDimmed ? 0.4 : 1) }
            if hasMenu {
                ActionMenu {
                    SongMenu(song: song) { navigator.open($0) }
                    if let remove { removeButton(remove) }
                } label: {
                    Image(systemName: "ellipsis").font(.system(size: 17)).foregroundStyle(Palette.textSecondary).frame(width: 44, height: 44)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("More for \(song.title)")
            }
        }
        // With buttons to decide, the row around it has the swipe.
        .swipeToQueue(hasMenu && !decides ? song : nil)
        .swipeActions(edge: .trailing) { if let remove { removeButton(remove).tint(Palette.swipeRed) } }
    }

    private var disc: some View {
        let sign = services.sign(of: song)
        return Button { services.press(song, otherwise: play) } label: {
            PlayDisc(size: .item, sign: sign).frame(width: 44, height: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(sign.word) \(song.title)")
    }

    private func removeButton(_ remove: @escaping () -> Void) -> some View {
        Button("Remove from Playlist", systemImage: "minus.circle", role: .destructive, action: remove)
    }

    private var content: some View {
        // Large text needs the whole width.
        let isLarge = textSize.isAccessibilitySize
        return HStack(spacing: 12) {
            switch lead {
            case .cover: if !isLarge { CoverView(id: song.coverArtId, side: 44) }
            case .number(let number):
                Text(number.map { "\($0)" } ?? "").role(.mono).foregroundStyle(Palette.textSecondary).frame(minWidth: 24)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(song.title).role(.body).lineLimit(isLarge ? 4 : 2)
                HStack(spacing: 6) {
                    if services.edits.isHearted(song) {
                        Image(systemName: "heart.fill").font(.caption).foregroundStyle(Palette.pink).accessibilityLabel("Favorite")
                    }
                    if services.downloads.songIDs.contains(song.id) {
                        Image(systemName: "arrow.down.circle.fill").font(.caption).foregroundStyle(Palette.green)
                            .accessibilityLabel("Downloaded")
                    }
                    Text(song.artistName).role(.small).foregroundStyle(Palette.textSecondary).lineLimit(isLarge ? 2 : 1)
                }
                if let note { Text(note).role(.small).foregroundStyle(Palette.textMuted).lineLimit(isLarge ? 2 : 1) }
                if song.isDiscovery { DiscoveryLabel(song: song, hasTag: !decides) }
                if isLarge { length }
            }
            Spacer(minLength: 0)
            // The buttons need the room.
            if !isLarge, !decides { length }
        }
        .contentShape(.rect)
    }

    private var length: some View {
        Text(playingTime(song.durationSecs)).role(.mono).foregroundStyle(Palette.textSecondary)
            .accessibilityLabel(spokenTime(song.durationSecs))
    }
}

extension View {
    /// Swiping the row to the right adds its song to the queue.
    func swipeToQueue(_ song: FfiTrack?) -> some View { modifier(SwipeToQueue(song: song)) }
}

private struct SwipeToQueue: ViewModifier {
    let song: FfiTrack?
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        content.swipeActions(edge: .leading, allowsFullSwipe: true) {
            if let song { AddToQueueButton(songs: [song]).tint(Palette.swipeGreen) }
        }
    }
}

/// Everything that can be done with a song.
struct SongMenu: View {
    let song: FfiTrack
    /// The song plays already, and its heart, stars and decision have their own buttons there.
    var isInPlayer = false
    let open: (Route) -> Void
    @Environment(AppServices.self) private var services

    var body: some View {
        if !isInPlayer { QueueActions(songs: [song]) }
        // A new song may be gone tomorrow, and the library knows nothing similar yet.
        if services.edits.pick(for: song) == nil { StartRadioButton { services.startRadio(from: song) } }
        AddToPlaylistButton(songs: [song], name: song.title)
        if !isInPlayer { EditActions(song: song) }
        if let id = song.albumId { Button("Go to Album", systemImage: "square.stack") { open(.album(id: id)) } }
        if let id = song.artistId {
            Button("Go to Artist", systemImage: "music.mic") { open(.artist(id: id, albumID: song.albumId)) }
        }
        // Its lyrics have their place there, if they can follow the song.
        if isInPlayer, services.lyrics.timed(for: song.id) != nil {
            let settings = services.connection.settings
            Button(settings.showsLyricsInPlayer ? "Lyrics: On" : "Lyrics: Off", systemImage: "quote.bubble") {
                settings.showsLyricsInPlayer.toggle()
            }
        }
        if services.offersDetails(of: song) {
            Button("Song Details", systemImage: "info.circle") { services.openDetails(of: song) }
        }
        // Nothing for a song that is here because of its album or playlist.
        let target = FfiPinTarget.track(id: song.id)
        if services.downloads.collections[target] != nil {
            Button("Remove Download", systemImage: "xmark.circle") { services.removeDownload(target) }
        } else if !services.downloads.songIDs.contains(song.id) {
            Button("Download", systemImage: "arrow.down.circle") { services.download(target) }
        }
        if services.offersDelete(of: song) { DeleteButton { services.deleting.ask(song) } }
    }
}

/// With the days that are left to decide.
struct DiscoveryLabel: View {
    let song: FfiTrack
    var hasTag = true
    @Environment(AppServices.self) private var services

    var body: some View {
        HStack(spacing: 6) {
            if hasTag { Tag(text: "DISCOVERY").accessibilityLabel("Discovery") }
            if let days = services.edits.pick(for: song).flatMap({ daysLeft($0) }) {
                Text(daysText(days)).role(.mono).foregroundStyle(Palette.textSecondary)
            }
        }
    }
}

/// Only looks at first, and asks before anything is deleted.
struct DeleteButton: View {
    let ask: () -> Void

    var body: some View { Button("Delete from Library", systemImage: "trash", role: .destructive, action: ask) }
}

struct StartRadioButton: View {
    let start: () -> Void

    var body: some View { Button("Start Radio", systemImage: "dot.radiowaves.left.and.right", action: start) }
}

struct QueueActions: View {
    let songs: [FfiTrack]
    @Environment(AppServices.self) private var services

    var body: some View {
        Button("Play Next", systemImage: "text.line.first.and.arrowtriangle.forward") {
            services.add(songs, asNext: true)
        }
        AddToQueueButton(songs: songs)
    }
}

private struct AddToQueueButton: View {
    let songs: [FfiTrack]
    @Environment(AppServices.self) private var services

    var body: some View {
        Button("Add to Queue", systemImage: "text.line.last.and.arrowtriangle.forward") { services.add(songs, asNext: false) }
    }
}

func songCount(_ count: Int) -> String { count == 1 ? "1 song" : "\(count) songs" }

/// Whole minutes are enough for a list.
func listLength(count: Int, seconds: Int64) -> String {
    guard seconds > 0 else { return songCount(count) }
    let minutes = max(1, Int((Double(seconds) / 60).rounded()))
    let hours = minutes / 60 > 0 ? "\(minutes / 60) hr" : nil
    let rest = minutes % 60 > 0 ? "\(minutes % 60) min" : nil
    return songCount(count) + " · " + [hours, rest].compactMap { $0 }.joined(separator: " ")
}

func playingTime(_ seconds: Int64) -> String {
    Duration.seconds(seconds).formatted(.time(pattern: seconds >= 3600 ? .hourMinuteSecond : .minuteSecond))
}

func spokenTime(_ seconds: Int64) -> String {
    Duration.seconds(seconds).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .wide))
}
