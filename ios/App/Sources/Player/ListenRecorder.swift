import Foundation
import Observation
import SoulbeetCore

/// The playlist or mood the music was started from. Its songs tell which of the queue belong to it.
struct PlaylistSource: Equatable {
    let id: String
    var songIDs: [String]
}

/// Remembers how far every album and playlist was heard, for Jump Back In.
/// The same rules as Soulbeet's Android app. The core leaves out Discovery songs.
@MainActor
@Observable
final class ListenRecorder {
    /// Goes up when the places may have changed.
    private(set) var version = 0

    private struct Place {
        let song: FfiTrack
        let source: PlaylistSource?
        let queueIndex: Int
        var seconds: Double
        let duration: Double
        let date: Date
    }
    /// The newest one of the song that plays, recorded or not.
    @ObservationIgnored private var last: Place?
    @ObservationIgnored private var recorded: Date?
    @ObservationIgnored private var writing: Task<Void, Never>?
    /// The last song of each album and playlist that has a place from here.
    @ObservationIgnored private var heard: [String: String] = [:]

    @ObservationIgnored private let player: PlayerService
    @ObservationIgnored private let library: LibraryStore
    @ObservationIgnored private let now: () -> Date
    @ObservationIgnored private let core: () -> (any SessionCore)?

    init(
        player: PlayerService, library: LibraryStore, now: @escaping () -> Date = { .now },
        core: @escaping () -> (any SessionCore)?
    ) {
        self.player = player
        self.library = library
        self.now = now
        self.core = core
        player.observe { [weak self] in self?.received($0) }
    }

    /// Records what plays right now. Call before the app may be closed.
    func flush() async {
        recordLast()
        await finishWriting()
    }

    func finishWriting() async { await writing?.value }

    /// False when another device played on.
    func isFromHere(_ tile: FfiResumeTile) -> Bool { heard[tile.collectionId] == tile.songId }

    /// Sends the new places and gets those of other devices. Call after every sync.
    func send() async {
        guard !player.isOffline, let core = core() else { return }
        try? await core.syncResumePoints()
        version += 1
    }

    private func received(_ change: PlayerService.Change) {
        switch change {
        case .moved:
            guard player.state == .playing, let song = player.currentSong else { return }
            let entries = player.queue.entries
            last = Place(
                song: song, source: player.source,
                queueIndex: entries.firstIndex { $0.id == player.queue.current?.id } ?? 0,
                seconds: player.position, duration: player.duration, date: now())
            if player.position >= 3, recorded.map({ now().timeIntervalSince($0) >= 15 }) ?? true { recordLast() }
        case .state:
            guard player.state == .paused || player.state == .stopped else { return }
            leave()
        case .song:
            // The end of the song before.
            leave()
        case .seeked, .queue:
            break
        }
    }

    private func leave() {
        defer {
            last = nil
            recorded = nil
        }
        guard let last, last.seconds >= 3 else { return }
        recordLast()
        let previous = writing
        writing = Task {
            await previous?.value
            await send()
        }
    }

    private func recordLast() {
        guard let place = last, place.seconds >= 3, let core = core() else { return }
        recorded = place.date
        // One after the other, so that the newest is the last.
        let previous = writing
        writing = Task {
            await previous?.value
            let (playlist, index) = await position(of: place)
            try? await core.recordListen(
                listen: FfiListen(
                    songId: place.song.id, playlistId: playlist, index: UInt32(index),
                    positionMs: UInt64(place.seconds * 1000), durationMs: UInt64(max(0, place.duration) * 1000),
                    playedAtMs: Int64(place.date.timeIntervalSince1970 * 1000)))
            if !place.song.isDiscovery, let collection = playlist ?? place.song.albumId { heard[collection] = place.song.id }
            version += 1
        }
    }

    /// A song that was added to the queue, or has left the playlist, does not belong to it. It counts for its album.
    private func position(of place: Place) async -> (playlist: String?, index: Int) {
        let id = place.song.id
        if let source = place.source, source.songIDs.contains(id) {
            // Other devices count in the server's order, which can be another one than here.
            let ids = (try? await library.songs(in: .playlist(id: source.id)).map(\.id)) ?? []
            if let first = ids.firstIndex(of: id) {
                // A playlist can hold a song twice.
                let isSamePlace = ids.indices.contains(place.queueIndex) && ids[place.queueIndex] == id
                return (source.id, isSamePlace ? place.queueIndex : first)
            }
        }
        let album = try? await library.songs(in: .album(id: place.song.albumId ?? ""))
        return (nil, album?.firstIndex { $0.id == id } ?? 0)
    }
}
