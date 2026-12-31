import SoulbeetCore
import SwiftUI

/// The only place in a row that downloads. It stays where it is while what it does changes.
struct SlotButton: View {
    let slot: CatalogSlot
    let title: String
    let isSong: Bool
    let press: () -> Void
    @Environment(AppServices.self) private var services
    @State private var changedAt = Date.distantPast

    var body: some View {
        Button {
            if !isTooSoonToPress(changedAt: changedAt, now: .now) { press() }
        } label: {
            face.frame(width: 44, height: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .opacity(isWaiting ? 0.4 : 1)
        .disabled(isWaiting || slot.kind == "getting")
        .accessibilityLabel(slotLabel(slot, title: title, isSong: isSong))
        .onChange(of: slot.kind) { changedAt = .now }
    }

    /// Nothing starts without a folder. What is here plays, and what is there leads to Transfers.
    private var isWaiting: Bool {
        switch slot {
        case .get, .failed, .choose: services.requests.folder == .missing
        case .getting, .inTransfers, .ready: false
        }
    }

    @ViewBuilder private var face: some View {
        switch slot {
        case .get where isSong: CloudPlay()
        case .get: icon("arrow.down.to.line", Palette.green)
        case .getting(let percent?, let isOld):
            Text("\(percent)%").role(.monoSmall).foregroundStyle(isOld ? Palette.textSecondary : Palette.green)
                .lineLimit(1).fixedSize().dynamicTypeSize(...DynamicTypeSize.xxLarge)
        // Nothing turns while nobody knows whether it still comes.
        case .getting(nil, isOld: true): icon("icloud.and.arrow.down", Palette.textSecondary)
        case .getting: ProgressView().tint(Palette.green)
        case .choose: icon("slider.horizontal.3", Palette.gold)
        case .failed: icon("arrow.clockwise", Palette.gold)
        case .inTransfers: icon("icloud.and.arrow.down", Palette.gold)
        case .ready: PlayDisc()
        }
    }

    private func icon(_ name: String, _ color: Color) -> some View {
        Image(systemName: name).font(.system(size: 20, weight: .medium)).foregroundStyle(color)
    }
}

/// Plays what the library has: full where a preview is a ring of the same size.
struct PlayDisc: View {
    var body: some View {
        // A triangle looks off when it stands in the exact middle.
        Image(systemName: "play.fill").font(.system(size: 12)).foregroundStyle(Palette.green).offset(x: 1)
            .frame(width: 28, height: 28).background(Palette.surfaceHighest, in: .circle)
    }
}

/// Downloads and plays, as on Soulbeet's website.
struct CloudPlay: View {
    var size: CGFloat = 23

    var body: some View {
        Image(systemName: "cloud.fill").font(.system(size: size)).foregroundStyle(Palette.green)
            .overlay {
                Image(systemName: "play.fill").font(.system(size: size * 0.42)).foregroundStyle(Palette.canvas)
                    .offset(x: size * 0.03, y: size * 0.06)
            }
    }
}

struct CatalogSongRow: View {
    let song: FfiOnlineTrackMatch
    /// On the page of its album, in the place of the cover.
    var number: Int?
    /// It comes with its album.
    var albumIsComing = false
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(PageClips.self) private var clips: PageClips?

    var body: some View {
        let own = services.requests.slot(of: song)
        let slot = albumIsComing && own == .get ? CatalogSlot.getting(percent: nil, isOld: false) : own
        let album = number == nil ? song.onlineAlbum : nil
        let clips = slot != .ready && services.clips.isOffered ? clips : nil
        CatalogRow(
            title: song.title, line: [song.artist, variant].compactMap { $0 }.joined(separator: " · "),
            picture: services.covers.source(of: song), number: number, slot: slot, isSong: true,
            clip: clips.map { ClipButton(key: song.key, title: song.title, page: $0) },
            clipNote: services.clips.edition(of: song.key).map(clipNotice),
            open: album.map { album in { navigator.open(.onlineAlbum(album)) } }
        ) {
            services.requests.press(song)
        } menu: {
            SlotEntries(slot: slot)
            if slot.canGet {
                Button("Download & Play", systemImage: "play.circle") { services.requests.get(song, plays: true) }
                    .disabled(services.requests.folder == .missing)
                Button("Download Only", systemImage: "arrow.down.to.line") { services.requests.get(song, plays: false) }
                    .disabled(services.requests.folder == .missing)
                Button("Choose a Source", systemImage: "slider.horizontal.3") { services.requests.chooseSource(for: song) }
            }
            if let album { Button("See Album", systemImage: "square.stack") { navigator.open(.onlineAlbum(album)) } }
        }
        .clipRow(clips == nil ? nil : song.key, on: self.clips)
        .swipeToQueue(slot == .ready ? services.catalog.owned.song(song) : nil)
    }

    /// Such as "Live", when the title does not say it.
    private var variant: String? {
        song.variantLabel?.unlessBlank.flatMap { song.title.localizedCaseInsensitiveContains($0) ? nil : $0 }
    }
}

struct CatalogAlbumRow: View {
    let album: FfiOnlineAlbumMatch
    /// On the page of its artist, what kind of release it is says more than the name.
    var isOfArtist = false
    let chooseEdition: (FfiOnlineAlbumMatch) -> Void
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator

    var body: some View {
        let slot = services.requests.slot(of: album)
        let facts = isOfArtist ? releaseFacts(album) : [album.artist, releaseYear(album)].compactMap { $0 }
        CatalogRow(
            title: album.title, line: facts.joined(separator: " · "), picture: services.covers.source(of: album), slot: slot,
            isSong: false, open: { navigator.open(.onlineAlbum(album)) }
        ) {
            services.press(album)
        } menu: {
            AlbumEntries(album: album, slot: slot) { chooseEdition(album) }
            Button("See Album", systemImage: "square.stack") { navigator.open(.onlineAlbum(album)) }
        }
    }
}

/// What the dots of an album offer, in its row and on its page.
struct AlbumEntries: View {
    let album: FfiOnlineAlbumMatch
    let slot: CatalogSlot
    let chooseEdition: () -> Void
    @Environment(AppServices.self) private var services

    var body: some View {
        SlotEntries(slot: slot)
        if slot.canGet {
            Button("Download", systemImage: "arrow.down.to.line") { services.requests.get(album) }
                .disabled(services.requests.folder == .missing)
            Button("Choose a Source", systemImage: "slider.horizontal.3") { services.requests.chooseSource(for: album) }
        }
        Button("Choose Edition", systemImage: "opticaldisc", action: chooseEdition)
    }
}

/// The way to its transfer.
private struct SlotEntries: View {
    let slot: CatalogSlot
    @Environment(AppServices.self) private var services

    var body: some View {
        if slot.kind == "transfers" || slot.kind == "getting" {
            Button("View Transfer", systemImage: "icloud.and.arrow.down") { services.requests.openTransfers() }
        }
    }
}

extension CatalogSlot {
    /// Nothing of it is here or on its way.
    var canGet: Bool { ["get", "failed", "choose"].contains(kind) }
}

/// Everything in it but the buttons only opens something.
private struct CatalogRow<Menu: View>: View {
    let title: String
    let line: String
    let picture: CatalogCovers.Source?
    var number: Int?
    let slot: CatalogSlot
    let isSong: Bool
    var clip: ClipButton?
    /// In the place of `line`, for as long as a preview is heard.
    var clipNote: String?
    let open: (() -> Void)?
    let press: () -> Void
    @ViewBuilder let menu: Menu
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        HStack(spacing: 0) {
            Button { open?() } label: { content }
                .buttonStyle(.plain)
                .accessibilityElement(children: .combine)
                .accessibilityRemoveTraits(open == nil ? .isButton : [])
            // Large text needs the width more than the height.
            let buttons = textSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 0)) : AnyLayout(HStackLayout(spacing: 0))
            buttons {
                clip
                SlotButton(slot: slot, title: title, isSong: isSong, press: press)
            }
            MoreButton(title: title) { menu }
        }
        .overlay(alignment: .bottomLeading) { SlotLine(slot: slot).offset(y: 8) }
    }

    private var content: some View {
        // Large text needs the whole width.
        let isLarge = textSize.isAccessibilitySize
        return HStack(spacing: 12) {
            if let number {
                Text("\(number)").role(.mono).foregroundStyle(Palette.textSecondary).frame(minWidth: 24)
                    .accessibilityLabel("Track \(number)")
            } else if !isLarge {
                CatalogPicture(source: picture, side: 48)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(title).role(.body).foregroundStyle(Palette.text).lineLimit(isLarge ? 4 : 2)
                ZStack(alignment: .topLeading) {
                    SlotText(slot: slot, line: line).lineLimit(isLarge ? 3 : 1)
                        .opacity(clipNote == nil ? 1 : 0).accessibilityHidden(clipNote != nil)
                    if let clipNote {
                        // Takes no height, so that nothing moves, whatever letters it has. The button says it to VoiceOver.
                        Text(clipNote).role(.small).foregroundStyle(Palette.textSecondary).lineLimit(1)
                            .fixedSize(horizontal: false, vertical: true).frame(height: 0, alignment: .top)
                            .accessibilityHidden(true)
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .contentShape(.rect)
    }
}

struct MoreButton<Entries: View>: View {
    let title: String
    @ViewBuilder let entries: Entries

    var body: some View {
        ActionMenu { entries } label: {
            Image(systemName: "ellipsis").font(.system(size: 17)).foregroundStyle(Palette.textSecondary)
                .frame(width: 44, height: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("More for \(title)")
    }
}

/// What happens, in the place of `line`.
struct SlotText: View {
    let slot: CatalogSlot
    let line: String

    var body: some View {
        if let note = slotNote(slot) {
            let isCalm = if case .getting(_, let isOld) = slot { isOld } else { false }
            Text(note).role(.small)
                .foregroundStyle(isCalm ? Palette.textSecondary : slot.kind == "getting" ? Palette.green : Palette.gold)
        } else {
            Text(line).role(.small).foregroundStyle(Palette.textSecondary)
        }
    }
}

/// Along the lower edge while files are coming. It takes no room.
struct SlotLine: View {
    let slot: CatalogSlot

    var body: some View {
        if case .getting(let percent?, let isOld) = slot {
            GeometryReader { space in
                Capsule().fill(isOld ? Palette.textMuted : Palette.greenSolid)
                    .frame(width: space.size.width * CGFloat(min(percent, 100)) / 100)
            }
            .frame(height: 2)
            .accessibilityHidden(true)
        }
    }
}

/// Two in a row, one with large text.
struct CatalogArtists: View {
    let artists: [FfiOnlineArtistMatch]
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        LazyVGrid(
            columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: textSize.isAccessibilitySize ? 1 : 2), spacing: 10
        ) {
            ForEach(named(artists, by: \.id)) { artist in
                Button { navigator.open(.onlineArtist(id: artist.row.id, name: artist.row.name)) } label: { card(artist.row) }
                    .buttonStyle(.plain)
                    .accessibilityElement(children: .combine)
            }
        }
    }

    private func card(_ artist: FfiOnlineArtistMatch) -> some View {
        HStack(spacing: 10) {
            CatalogPicture(source: services.covers.source(of: artist), side: 44, isArtist: true)
            VStack(alignment: .leading, spacing: 1) {
                Text(artist.name).role(.small, weight: .semibold).foregroundStyle(Palette.text)
                if let about = artist.disambiguation?.unlessBlank ?? fansText(artist.fanCount) {
                    Text(about).role(.small).foregroundStyle(Palette.textSecondary)
                }
            }
            .lineLimit(textSize.isAccessibilitySize ? 3 : 1)
            Spacer(minLength: 0)
        }
        .padding(8)
        .frame(maxHeight: .infinity)
        .card()
        .contentShape(.rect)
    }
}

/// Holds the place of a kind that is still looked up.
struct PendingRows: View {
    let kind: FfiCatalogSection

    var body: some View {
        let isArtists = kind == .artists
        HStack(spacing: isArtists ? 10 : 12) {
            if isArtists {
                ForEach(0..<2, id: \.self) { _ in shape(Corner.md) }
            } else {
                shape(Corner.xs).frame(width: 48)
                VStack(alignment: .leading, spacing: 8) {
                    shape(Corner.xs).frame(width: 160, height: 12)
                    shape(Corner.xs).frame(width: 96, height: 10)
                }
                Spacer(minLength: 0)
            }
        }
        .frame(height: isArtists ? 60 : 48)
        .listRowSeparator(.hidden)
        .accessibilityElement()
        .accessibilityLabel(pendingText(kind))
    }

    private func shape(_ corner: CGFloat) -> some View { RoundedRectangle(cornerRadius: corner).fill(Palette.surface) }
}

/// Such as `Tracks`, over the rows of a part.
struct CatalogSubheading<Beside: View>: View {
    let title: String
    /// Never makes the row higher.
    let beside: Beside

    init(_ title: String, @ViewBuilder beside: () -> Beside = { EmptyView() }) {
        self.title = title
        self.beside = beside()
    }

    var body: some View {
        Text(title).role(.body, weight: .semibold).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .trailing) { beside }
            .padding(.top, 8).listRowSeparator(.hidden)
    }
}

/// Why the buttons are dimmed.
struct FolderNote: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        if services.requests.folder == .missing {
            Label("No music folder yet. Choose one on the Soulbeet website.", systemImage: "folder.badge.questionmark")
                .role(.small).foregroundStyle(Palette.gold).listRowSeparator(.hidden)
        }
    }
}

extension View {
    /// Looks for the music folder whenever the page appears, and tells the list of transfers what it shows.
    func catalogPage(songs: [FfiOnlineTrackMatch]) -> some View { modifier(CatalogPage(songs: songs)) }
}

private struct CatalogPage: ViewModifier {
    let songs: [FfiOnlineTrackMatch]
    @Environment(AppServices.self) private var services
    @Environment(\.scenePhase) private var phase

    func body(content: Content) -> some View {
        content
            .task(id: phase) { if phase == .active { await services.requests.checkFolder() } }
            .onChange(of: songs, initial: true) { services.requests.watch(songs) }
    }
}
