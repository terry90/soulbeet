import SoulbeetCore
import SwiftUI

/// What somebody shared, to play as soon as it is in the library on this phone.
struct SharedMusicScreen: View {
    let batchID: String
    /// Closes the notifications.
    let close: () -> Void
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(\.scenePhase) private var phase
    @State private var share: FfiShareBatchDetail?
    @State private var songs: [String: FfiTrack] = [:]
    @State private var album: String?
    @State private var failure: String?
    @State private var attempt = 0

    private struct Request: Equatable {
        let moment: AppServices.Moment
        let attempt: Int
        let isOnScreen: Bool
    }

    var body: some View {
        Group {
            if let share {
                PlainList {
                    top(share).listRowSeparator(.hidden)
                    ForEach(share.tracks, id: \.shareId) { row($0) }
                }
            } else if let failure {
                Message(title: "Could Not Load Shared Music", icon: "exclamationmark.triangle", text: failure) {
                    Button("Try Again") { attempt += 1 }.buttonStyle(FilledButton())
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .pageTop("Shared Music")
        .task(id: Request(moment: services.moment, attempt: attempt, isOnScreen: phase != .background)) {
            await load()
            // The server still adds some of them to its library. Music can keep the app running in the background.
            while phase != .background, let share, share.indexingCount > 0, !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(10)) } catch { return }
                await load()
            }
        }
    }

    /// In the order they were shared, those that are here.
    private var playable: [FfiTrack] { share?.tracks.compactMap { $0.songId.flatMap { songs[$0] } } ?? [] }

    private func top(_ share: FfiShareBatchDetail) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 14) {
                CoverView(id: share.coverArtId, side: 88)
                VStack(alignment: .leading, spacing: 4) {
                    Text(share.albumName ?? (share.tracks.count == 1 ? "Shared Track" : "Shared Tracks")).role(.titleLarge)
                        .foregroundStyle(Palette.text).lineLimit(3)
                    Text("Shared by \(share.senderUsername.isEmpty ? "Someone" : share.senderUsername)").role(.body)
                        .foregroundStyle(Palette.textSecondary)
                }
            }
            .accessibilityElement(children: .combine)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { buttons }
                VStack(alignment: .leading, spacing: 10) { buttons }
            }
        }
        .padding(.vertical, 8)
    }

    @ViewBuilder private var buttons: some View {
        Button { services.play(playable) } label: { PlayLabel(word: "Play") }
            .buttonStyle(FilledButton(plays: true)).lineLimit(1).disabled(playable.isEmpty)
        Button { services.play(playable, shuffled: true) } label: {
            Image(systemName: "shuffle").font(.system(size: 18, weight: .medium))
        }
        .buttonStyle(.plain).modifier(RoundButton()).opacity(playable.isEmpty ? 0.4 : 1).disabled(playable.isEmpty)
        .accessibilityLabel("Shuffle")
        if let album {
            Button("Open Album") {
                close()
                navigator.open(.album(id: album))
            }
            .buttonStyle(FilledButton()).lineLimit(1)
        }
    }

    @ViewBuilder private func row(_ track: FfiShareBatchTrack) -> some View {
        if let song = track.songId.flatMap({ songs[$0] }) {
            // Its menu leads to pages behind this one.
            SongRow(song: song, hasMenu: false, hasDisc: true) {
                if let index = playable.firstIndex(where: { $0.id == song.id }) { services.play(playable, at: index) }
            }
        } else {
            HStack(spacing: 12) {
                CoverView(id: track.coverArtId, side: 44)
                VStack(alignment: .leading, spacing: 3) {
                    Text(track.title).role(.body, weight: .medium)
                    Text(track.status == .removed ? "No longer available" : "Not in your library yet").role(.small)
                }
                .foregroundStyle(Palette.textMuted)
            }
            .padding(.vertical, 4)
            .accessibilityElement(children: .combine)
        }
    }

    private func load() async {
        do {
            let new = try await services.inbox.songs(of: batchID)
            let ids = new.tracks.filter { $0.status != .removed }.compactMap(\.songId)
            let found = try await services.library.songs(ids: ids)
            let albumID = new.isAlbum ? new.albumId : nil
            var album: String?
            if let albumID, try await services.library.album(id: albumID) != nil { album = albumID }
            guard !Task.isCancelled else { return }
            songs = Dictionary(found.map { ($0.id, $0) }) { first, _ in first }
            self.album = album
            share = new
            failure = nil
        } catch FfiError.ServerHttp(status: 404, _) {
            failure = "This shared music is no longer available."
        } catch {
            if !Task.isCancelled { failure = plainText(error) }
        }
    }
}
