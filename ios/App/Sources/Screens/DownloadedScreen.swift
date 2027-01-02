import SoulbeetCore
import SwiftUI

struct DownloadedList: View {
    @Environment(AppServices.self) private var services
    @State private var kept = LibraryStore.Kept()

    private struct Request: Equatable {
        let targets: Set<FfiPinTarget>
        let moment: AppServices.Moment
        let order: ListOrder
    }

    var body: some View {
        let downloads = services.downloads
        let order = services.choices.order(of: .downloaded)
        CardList {
            Section {
                StorageRow()
            } footer: {
                Text("Downloads continue while Soulbeet is open or playing music.").role(.small).foregroundStyle(Palette.textSecondary)
            }
            if let pause = downloads.pause { Section { PauseRows(pause: pause) } }
            // Mixes are on the Home page.
            if downloads.collections.keys.allSatisfy(\.isMix) {
                Text("Albums, playlists and songs you download appear here.").foregroundStyle(Palette.textSecondary)
            }
            if downloads.keeps(.starred) {
                Section { row(.starred, "Favorites", cover: nil, icon: "heart.fill", route: .section(.favorites)) }
            }
            if !kept.albums.isEmpty {
                Section {
                    ForEach(kept.albums, id: \.id) { album in
                        row(
                            .album(id: album.id), album.name, cover: album.coverArtId, icon: "square.stack",
                            route: .album(id: album.id))
                    }
                } header: {
                    ListHeading("Albums")
                }
            }
            if !kept.playlists.isEmpty {
                Section {
                    ForEach(kept.playlists, id: \.id) { playlist in
                        row(
                            .playlist(id: playlist.id), playlist.name, cover: playlist.coverArtId, icon: "music.note.list",
                            route: .playlist(id: playlist.id, name: playlist.name), mixSlug: playlist.slug)
                    }
                } header: {
                    ListHeading("Playlists")
                }
            }
            if !kept.songs.isEmpty {
                Section {
                    ForEach(Array(kept.songs.enumerated()), id: \.element.id) { index, song in
                        HStack(spacing: 4) {
                            SongRow(song: song) { services.play(kept.songs, at: index) }
                            if downloads.collections[.track(id: song.id)] != .complete {
                                DownloadButton(target: .track(id: song.id), name: song.title).buttonStyle(.borderless)
                            }
                        }
                    }
                } header: {
                    ListHeading("Songs")
                }
            }
        }
        .refreshable { await services.sync.syncNow() }
        .pageActions { if !kept.isEmpty { SortMenu(list: .downloaded) } }
        .task(id: Request(targets: Set(downloads.collections.keys), moment: services.moment, order: order)) {
            if let new = try? await services.library.downloaded(), !Task.isCancelled { kept = new.sorted(by: order) }
        }
    }

    private func row(_ target: FfiPinTarget, _ name: String, cover: String?, icon: String, route: Route, mixSlug: String? = nil) -> some View {
        HStack(spacing: 12) {
            NavigationLink(value: route) {
                NamedRow(
                    cover: cover, icon: icon, name: name, detail: services.downloads.collections[target].map(progressText), mixSlug: mixSlug)
            }
            DownloadButton(target: target, name: name).buttonStyle(.borderless)
        }
    }
}
