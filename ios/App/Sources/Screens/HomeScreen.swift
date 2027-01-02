import SoulbeetCore
import SwiftUI

struct HomeScreen: View {
    let account: Account
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(\.dynamicTypeSize) private var textSize
    @State private var home: HomeContent?
    @State private var error: String?
    @State private var isShowingSettings = false
    @State private var isShowingDevices = false
    @State private var isShowingNotifications = false
    @State private var isSigningIn = false
    @ScaledMetric(relativeTo: .subheadline) private var cardSide: CGFloat = 140

    private struct Request: Equatable {
        let moment: AppServices.Moment
        let places: Int
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                if StatusNotes.isNeeded(services) {
                    StatusCard(isSigningIn: $isSigningIn).padding(.horizontal, 16)
                }
                if let home {
                    if !home.tiles.isEmpty { jumpBackIn(home.tiles) }
                    if let mix = home.mixes.seasonal { MixCard(mix: mix, shape: .strip).padding(.horizontal, 16) }
                    if !services.edits.deck.isEmpty { reviewButton(services.edits.deck.count) }
                    if !home.mixes.topMoments.isEmpty { mixes("Right Now", home.mixes.topMoments, shape: .wide) }
                    if !home.mixes.dailyMixes.isEmpty { mixes("Daily Mixes", home.mixes.dailyMixes, shape: .small) }
                    if !home.playlists.isEmpty {
                        row("Playlists", all: .section(.playlists)) {
                            ForEach(home.playlists, id: \.id) { PlaylistCard(playlist: $0, side: min(cardSide, 220)) }
                        }
                    }
                    if !home.albums.isEmpty {
                        row("Recently Added", all: .section(.albums)) {
                            ForEach(home.albums, id: \.id) { AlbumCard(album: $0, side: min(cardSide, 220)) }
                        }
                    }
                }
            }
            .padding(.vertical, 12)
            // Without anything to show, the page and its background would be as narrow as the nothing in it.
            .frame(maxWidth: .infinity)
        }
        .overlay {
            if let error {
                Message(title: "Could Not Read Your Library", icon: "exclamationmark.triangle", text: error)
            } else if home?.isEmpty == true {
                NothingHere(text: "Your Library Is Empty", icon: "music.note.house")
            }
        }
        .pageTop("Home", .first) {
            HStack(spacing: 4) {
                Button { isShowingDevices = true } label: { CountedIcon(icon: "hifispeaker.2") }
                    .accessibilityLabel(memberText("player.devices"))
                Button { isShowingNotifications = true } label: { CountedIcon(icon: "bell", count: services.inbox.unread) }
                    .accessibilityLabel("Notifications")
                    .accessibilityValue(services.inbox.unread > 0 ? "\(services.inbox.unread) unread" : "")
                Button { isShowingSettings = true } label: { CountedIcon(icon: "gearshape") }.accessibilityLabel("Settings")
            }
            // iOS would put more room around them in Classic than in Liquid Glass.
            .buttonStyle(.plain)
        }
        .refreshable { await services.sync.syncNow() }
        .task(id: Request(moment: services.moment, places: services.recorder.version)) {
            do {
                let new = try await services.library.home()
                guard !Task.isCancelled else { return }
                home = new
                error = nil
            } catch {
                if home == nil { self.error = plainText(error) }
            }
        }
        .sheet(isPresented: $isShowingDevices) { DevicesScreen() }
        .sheet(isPresented: $isShowingSettings) { SettingsScreen(account: account) }
        .sheet(isPresented: $isShowingNotifications) { NotificationsScreen() }
        .signInAgain(isPresented: $isSigningIn, account: account)
    }

    private func jumpBackIn(_ tiles: [FfiResumeTile]) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Heading("Jump Back In")
            LazyVGrid(
                columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: textSize.isAccessibilitySize ? 1 : 2),
                spacing: 8
            ) {
                // The place moves on while music plays, but it stays the same tile.
                ForEach(tiles, id: \.collection) { ResumeTile(tile: $0) }
            }
        }
        .padding(.horizontal, 16)
    }

    /// Large text needs the whole width.
    private var heading: AnyLayout {
        textSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0)) : AnyLayout(HStackLayout())
    }

    private func reviewButton(_ count: Int) -> some View {
        Button { navigator.select(.discover) } label: {
            HStack(spacing: 10) {
                Image(systemName: "sparkles").font(.system(size: 16))
                Text(count == 1 ? "1 new song to review" : "\(count) new songs to review").role(.small, weight: .medium)
                    .foregroundStyle(Palette.text)
                Spacer(minLength: 0)
                Image(systemName: "arrow.right").font(.system(size: 15, weight: .semibold))
            }
            .foregroundStyle(Palette.pink)
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 14).padding(.vertical, 12)
            .frame(minHeight: 52)
            .background(Palette.pinkSurface, in: .rect(cornerRadius: Corner.md))
            .overlay { RoundedRectangle(cornerRadius: Corner.md).strokeBorder(Palette.pink.opacity(0.35)) }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityHint("Opens Discover")
        .padding(.horizontal, 16)
    }

    private func mixes(_ title: String, _ mixes: [FfiPlaylist], shape: MixCard.Shape) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Heading(title).padding(.horizontal, 16)
            MixRow(mixes: mixes, shape: shape)
        }
    }

    private func row(_ title: String, all: Route, @ViewBuilder cards: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            heading {
                Heading(title)
                if !textSize.isAccessibilitySize { Spacer() }
                NavigationLink(value: all) {
                    Text("See All").role(.small, weight: .semibold).foregroundStyle(Palette.green)
                        .frame(minWidth: 44, minHeight: 44).contentShape(.rect)
                }
                .accessibilityLabel("See All, \(title)")
            }
            .padding(.horizontal, 16)
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHStack(alignment: .top, spacing: 16) { cards() }.padding(.horizontal, 16)
            }
        }
    }
}

private struct ResumeTile: View {
    let tile: FfiResumeTile
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(\.dynamicTypeSize) private var textSize

    /// How much of the song was played.
    private var progress: Double {
        tile.durationMs > 0 ? min(max(Double(tile.positionMs) / Double(tile.durationMs), 0), 1) : 0
    }

    var body: some View {
        let sign = services.sign(of: tile)
        let isDimmed = sign == .play && services.isOffline && !services.downloads.songIDs.contains(tile.songId)
        Button { services.resume(tile) } label: {
            // Tight, so that a long word of the name fits beside the disc on a narrow iPhone.
            HStack(spacing: 4) {
                CoverView(
                    id: tile.coverArtId, side: 44, icon: tile.playlist ? "music.note.list" : "square.stack",
                    mixSlug: tile.playlist ? tile.slug : nil, mixActive: sign == .pause)
                VStack(alignment: .leading, spacing: 3) {
                    Text(tile.title).role(.small, weight: .semibold).foregroundStyle(Palette.text)
                        .lineLimit(textSize.isAccessibilitySize ? 3 : 2).minimumScaleFactor(0.85)
                    Text(tile.subtitle).role(.small).foregroundStyle(Palette.textSecondary).lineLimit(1)
                }
                .padding(.leading, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
                PlayDisc(size: .item, sign: sign)
            }
            .multilineTextAlignment(.leading)
            .padding(8)
            .frame(maxHeight: .infinity)
            .overlay(alignment: .bottomLeading) {
                GeometryReader { space in
                    Rectangle().fill(Palette.green).frame(width: space.size.width * progress)
                }
                .frame(height: 3)
            }
            .background(Palette.surface)
            .clipShape(.rect(cornerRadius: Corner.md))
            .overlay { RoundedRectangle(cornerRadius: Corner.md).strokeBorder(Palette.border) }
            .contentShape(.rect(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .opacity(isDimmed ? 0.4 : 1)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(sign.word) \(tile.title), \(tile.subtitle)")
        .accessibilityHint(isDimmed ? "Not on your iPhone" : sign == .play ? "Continues where you stopped" : "")
        .holdMenu {
            if tile.playlist {
                Button("Go to Playlist", systemImage: "music.note.list") {
                    navigator.open(.playlist(id: tile.collectionId, name: tile.title))
                }
            } else {
                Button("Go to Album", systemImage: "square.stack") { navigator.open(.album(id: tile.collectionId)) }
            }
        }
    }
}

struct AlbumCard: View {
    let album: FfiAlbum
    let side: CGFloat

    var body: some View {
        Card(
            route: .album(id: album.id), cover: album.coverArtId, icon: "square.stack", title: album.name,
            subtitle: album.artistName, side: side)
    }
}

private struct PlaylistCard: View {
    let playlist: FfiPlaylist
    let side: CGFloat

    var body: some View {
        Card(
            route: .playlist(id: playlist.id, name: playlist.name), cover: playlist.coverArtId, icon: "music.note.list",
            title: playlist.name, subtitle: songCount(Int(playlist.songCount)), side: side, mixSlug: playlist.slug)
    }
}

private struct Card: View {
    let route: Route
    let cover: String?
    let icon: String
    let title: String
    let subtitle: String
    let side: CGFloat
    var mixSlug: String?

    var body: some View {
        NavigationLink(value: route) {
            VStack(alignment: .leading, spacing: 2) {
                CoverView(id: cover, side: side, icon: icon, mixSlug: mixSlug).padding(.bottom, 4)
                Text(title).role(.small, weight: .semibold).foregroundStyle(Palette.text).lineLimit(2)
                Text(subtitle).role(.small).foregroundStyle(Palette.textSecondary).lineLimit(1)
            }
            .multilineTextAlignment(.leading)
            .frame(width: side, alignment: .leading)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
    }
}

extension FfiResumeTile {
    fileprivate var collection: String { (playlist ? "playlist:" : "album:") + collectionId }
}
