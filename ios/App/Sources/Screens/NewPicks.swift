import SoulbeetCore
import SwiftUI

/// The new songs from Discovery, one at a time.
struct NewPicks: View {
    @Environment(AppServices.self) private var services
    @State private var saved = ShownPick()
    /// Room for a reason stands on every card or on none, so that the buttons stay where they are.
    @State private var hasReasons = false
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        let deck = services.edits.deck
        let ids = deck.map(\.id)
        let shown = saved.follow(ids)
        let card = deck.indices.contains(shown.at) ? deck[shown.at] : nil
        VStack(alignment: .leading, spacing: 8) {
            heading {
                Heading("New Picks")
                if card != nil {
                    if !textSize.isAccessibilitySize { Spacer(minLength: 0) }
                    Text("\(shown.at + 1) of \(deck.count)").role(.small).foregroundStyle(Palette.textSecondary)
                    Button { skip(shown, deck) } label: {
                        Label("Skip", systemImage: "forward.end").role(.small, weight: .semibold)
                            .foregroundStyle(Palette.textSecondary).frame(minWidth: 44, minHeight: 44).contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .disabled(deck.count < 2)
                    .opacity(deck.count < 2 ? 0.42 : 1)
                }
            }
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            if let card {
                PickCard(pick: card, keepsReason: hasReasons) { play(card, in: deck) }
            } else {
                nothing
            }
        }
        .padding(.horizontal, 16)
        .onChange(of: ids, initial: true) {
            saved = shown
            if deck.contains(where: { pickReason($0.row.reasonJson) != nil }) { hasReasons = true }
        }
    }

    /// Large text needs a line for each.
    private var heading: AnyLayout {
        textSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4)) : AnyLayout(HStackLayout(spacing: 16))
    }

    private var nothing: some View {
        let isLoading = !services.hasSynced && services.sync.status == .syncing
        return HStack(spacing: 12) {
            if isLoading { ProgressView() }
            VStack(alignment: .leading, spacing: 4) {
                Text(isLoading ? "Getting your library" : "All caught up").role(.body, weight: .semibold)
                    .foregroundStyle(Palette.text)
                if !isLoading {
                    Text("Every new song has been reviewed.").role(.small).foregroundStyle(Palette.textSecondary)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(16)
        .card()
        .accessibilityElement(children: .combine)
    }

    /// A song that plays hands over to the next one.
    private func skip(_ shown: ShownPick, _ deck: [WaitingSong]) {
        let next = shown.next(deck.map(\.id))
        let isPlaying = services.shown.isActive && services.shown.currentSong?.id == deck[shown.at].song.id
        saved = next
        if isPlaying { services.play(deck.map(\.song), at: next.at) }
    }

    private func play(_ card: WaitingSong, in deck: [WaitingSong]) {
        if services.shown.currentSong?.id == card.song.id { return services.shown.togglePlay() }
        services.play(deck.map(\.song), at: deck.firstIndex(of: card))
    }
}

private struct PickCard: View {
    let pick: WaitingSong
    let keepsReason: Bool
    let play: () -> Void
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        let days = services.edits.pick(for: pick.song).flatMap { daysLeft($0) }
        let isLarge = textSize.isAccessibilitySize
        let layout = isLarge ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12)) : AnyLayout(HStackLayout(alignment: .top, spacing: 12))
        VStack(alignment: .leading, spacing: 16) {
            layout {
                cover
                VStack(alignment: .leading, spacing: 4) {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 6) { tags(days) }
                        VStack(alignment: .leading, spacing: 4) { tags(days) }
                    }
                    Text(pick.song.title).role(.title, weight: .semibold).foregroundStyle(Palette.text).lineLimit(isLarge ? 4 : 1)
                    Text(artistAndAlbum).role(.small).foregroundStyle(Palette.textSecondary).lineLimit(isLarge ? 4 : 1)
                    if keepsReason { reason(isLarge) }
                    if let days, days > 0 { Text(daysText(days)).role(.mono).foregroundStyle(Palette.textSecondary) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
            }
            // Another song starts with fresh buttons.
            DecisionRow(song: pick.song).id(pick.id)
        }
        .padding(15)
        .card(corner: Corner.lg)
    }

    @ViewBuilder private func tags(_ days: Int?) -> some View {
        if days == 0 { Tag(text: "LAST DAY", color: Palette.red, fill: Palette.redSurface).accessibilityLabel("Last day") }
        let name = discoveryName(profile: pick.row.profileSlug, mix: pick.row.mixSlug)
        Tag(text: name.uppercased(), color: Palette.textSecondary, fill: Palette.surfaceHigh).accessibilityLabel(name)
    }

    /// A single is often named like its only song.
    private var artistAndAlbum: String {
        let album = pick.song.albumName
        let isNew = !album.isEmpty && album.caseInsensitiveCompare(pick.song.title) != .orderedSame
        return isNew ? "\(pick.song.artistName) · \(album)" : pick.song.artistName
    }

    @ViewBuilder private func reason(_ isLarge: Bool) -> some View {
        let text = pickReason(pick.row.reasonJson)
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if text != nil { Image(systemName: "sparkles").font(.system(size: 12)).foregroundStyle(Palette.pink).accessibilityHidden(true) }
            if isLarge { Text(text ?? "") } else { Text(text ?? " ").lineLimit(2, reservesSpace: true) }
        }
        .role(.small).foregroundStyle(Palette.textSecondary)
        .accessibilityHidden(text == nil)
    }

    private var cover: some View {
        let isPlaying = services.shown.isActive && services.shown.currentSong?.id == pick.song.id
        return Button(action: play) {
            CoverView(id: pick.song.coverArtId, side: 72)
                .overlay {
                    Image(systemName: isPlaying ? "pause.fill" : "play.fill").font(.system(size: 14, weight: .bold))
                        .foregroundStyle(isPlaying ? Palette.greenInk : .white)
                        .frame(width: 34, height: 34)
                        .background(isPlaying ? Palette.greenSolid : .black.opacity(0.65), in: .circle)
                }
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(isPlaying ? "Pause" : "Play") \(pick.song.title)")
    }
}

/// Drop, Favorite & Keep, and Keep, for a song that waits for a decision.
struct DecisionRow: View {
    let song: FfiTrack
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var textSize
    /// A second tap would decide about a song that is decided.
    @State private var isDeciding = false

    var body: some View {
        Group {
            if textSize.isAccessibilitySize {
                VStack(spacing: 8) { buttons(isBelow: false) }
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { buttons(isBelow: false) }
                    HStack(spacing: 8) { buttons(isBelow: true) }
                    VStack(spacing: 8) { buttons(isBelow: false) }
                }
            }
        }
        .buttonStyle(.plain)
        .disabled(isDeciding)
    }

    @ViewBuilder private func buttons(isBelow: Bool) -> some View {
        button("Drop", "hand.thumbsdown", Palette.red, Palette.redSurface, isBelow) { services.edits.drop(song) }
        button("Favorite & Keep", "heart", Palette.pink, Palette.pinkSurface, isBelow) {
            decide { await services.edits.favoriteAndKeep(song) }
        }
        button("Keep", "checkmark", Palette.green, Palette.greenSurface, isBelow) { decide { await services.edits.keep(song) } }
    }

    private func decide(_ action: @escaping () async -> Void) {
        isDeciding = true
        Task {
            await action()
            isDeciding = false
        }
    }

    private func button(
        _ title: String, _ icon: String, _ color: Color, _ fill: Color, _ isBelow: Bool, action: @escaping () -> Void
    ) -> some View {
        let layout = isBelow ? AnyLayout(VStackLayout(spacing: 4)) : AnyLayout(HStackLayout(spacing: 6))
        return Button(action: action) {
            layout {
                Image(systemName: icon).font(.system(size: 14, weight: .semibold))
                Text(title).role(.small, weight: .semibold).lineLimit(1).fixedSize()
            }
            .foregroundStyle(color)
            .padding(.horizontal, 10).padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(fill, in: .rect(cornerRadius: Corner.md))
            .contentShape(.rect)
        }
        .accessibilityLabel(title)
    }
}

/// Every new song that waits for a decision, in the library.
struct WaitingSongsList: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        let deck = services.edits.deck
        let songs = deck.map(\.song)
        ZStack {
            if deck.isEmpty {
                NothingHere(
                    text: "All Caught Up", icon: "sparkles", explanation: "New songs from Discovery wait here until you keep or drop them.")
            } else {
                PlainList {
                    PlayRow(songs: songs)
                    ForEach(deck) { pick in
                        VStack(alignment: .leading, spacing: 12) {
                            SongRow(song: pick.song, decides: true) { services.play(songs, at: deck.firstIndex(of: pick)) }
                            if textSize.isAccessibilitySize { DecisionRow(song: pick.song) }
                        }
                        .swipeToQueue(pick.song)
                    }
                }
            }
        }
        .refreshable { await services.sync.syncNow() }
    }
}

/// Drop and Keep at the end of a row. The heart is in the menu of the song.
struct DecisionCircles: View {
    let song: FfiTrack
    @Environment(AppServices.self) private var services
    /// A second tap would decide about a song that is decided.
    @State private var isDeciding = false

    var body: some View {
        HStack(spacing: 0) {
            circle("Drop", "hand.thumbsdown", Palette.red, Palette.redSurface) { services.edits.drop(song) }
            circle("Keep", "checkmark", Palette.green, Palette.greenSurface) {
                isDeciding = true
                Task {
                    await services.edits.keep(song)
                    isDeciding = false
                }
            }
        }
        .buttonStyle(.plain)
        .disabled(isDeciding)
    }

    private func circle(_ title: String, _ icon: String, _ color: Color, _ fill: Color, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon).font(.system(size: 14, weight: .semibold)).foregroundStyle(color)
                .frame(width: 36, height: 36).background(fill, in: .circle)
                .frame(width: 44, height: 44).contentShape(.rect)
        }
        .accessibilityLabel("\(title) \(song.title)")
    }
}
