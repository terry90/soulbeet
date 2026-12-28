import SoulbeetCore
import SwiftUI

/// Songs that wait for a playlist.
struct SongsToAdd {
    let songs: [FfiTrack]
    /// Of the song, album or playlist they come from.
    let name: String
    var ids: [String] { songs.map(\.id) }
}

/// Which playlist gets the songs. Only those that the user can change.
struct PlaylistPicker: View {
    let adding: SongsToAdd
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    /// Holds some of the songs already.
    @State private var doubtful: (playlist: FfiPlaylist, count: Int)?

    var body: some View {
        let playlists = services.playlists
        NavigationStack {
            Loaded(emptyText: "", emptyIcon: "", load: services.library.playlists, isEmpty: { _ in false }) { all in
                PlainList {
                    NavigationLink {
                        PlaylistDetails(playlist: nil, adding: adding, done: { dismiss() }) { _ in }
                    } label: {
                        Label("New Playlist", systemImage: "plus").role(.body, weight: .semibold).foregroundStyle(Palette.green)
                            .frame(minHeight: 44)
                    }
                    if let failure = playlists.failure { Text(failure).role(.small).foregroundStyle(Palette.red) }
                    ForEach(pinnedFirst(all.filter(playlists.canEdit), pins: services.choices.pinnedPlaylists), id: \.id) { playlist in
                        Button { choose(playlist) } label: {
                            NamedRow(
                                cover: playlist.coverArtId, icon: "music.note.list", name: playlist.name,
                                detail: songCount(Int(playlist.songCount)), side: 52,
                                isPinned: services.choices.pinnedPlaylists.contains(playlist.id))
                                .frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                    }
                    .disabled(playlists.isSending)
                }
            }
            .overlay { if playlists.isSending { ProgressView().controlSize(.large) } }
            .pageTop("Add to Playlist", .sheet) { Button("Close", systemImage: "xmark") { dismiss() } }
        }
        .onAppear { playlists.failure = nil }
        .question(
            "Already in This Playlist", isPresented: Binding { doubtful != nil } set: { if !$0 { doubtful = nil } }, presenting: doubtful
        ) { found in
            Button("Cancel", role: .cancel) {}
            Button("Add Anyway") { add(to: found.playlist) }
        } message: { found in
            Text(
                adding.songs.count == 1
                    ? "“\(adding.name)” is in “\(found.playlist.name)” already."
                    : "\(songCount(found.count)) of \(adding.songs.count) \(found.count == 1 ? "is" : "are") in “\(found.playlist.name)” already.")
        }
    }

    private func choose(_ playlist: FfiPlaylist) {
        Task {
            let count = await services.playlists.alreadyThere(adding.ids, in: playlist.id)
            if count > 0 { doubtful = (playlist, count) } else { add(to: playlist) }
        }
    }

    private func add(to playlist: FfiPlaylist) {
        Task {
            guard await services.playlists.add(adding.ids, to: playlist.id) else { return }
            dismiss()
            services.player.tell("Added to \(playlist.name).")
        }
    }
}

/// For the menu of a song, album or playlist.
struct AddToPlaylistButton: View {
    let songs: [FfiTrack]
    let name: String
    @Environment(AppServices.self) private var services

    var body: some View {
        // Another device can play songs that this library does not have, and new songs may be dropped tomorrow.
        let songs = songs.filter { services.edits.pick(for: $0) == nil && ($0.suffix != nil || services.shown.isInLibrary($0.id)) }
        if !songs.isEmpty {
            Button("Add to Playlist…", systemImage: "text.badge.plus") {
                services.playlists.form = .choose(SongsToAdd(songs: songs, name: name))
            }
        }
    }
}
