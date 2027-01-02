import Foundation
import SoulbeetCore

/// Saves the queue and brings it back, paused, at the next start.
@MainActor
final class QueueKeeper {
    private let player: PlayerService
    private let reporter: PlayReporter
    private let library: LibraryStore
    private let defaults: UserDefaults
    private let core: () -> (any SessionCore)?
    /// Before the old queue is back, saving would overwrite it.
    private var isReady = false
    private var lastSave = ContinuousClock.now
    private var writing: Task<Void, Never>?

    init(
        player: PlayerService, reporter: PlayReporter, library: LibraryStore, defaults: UserDefaults = .standard,
        core: @escaping () -> (any SessionCore)?
    ) {
        self.player = player
        self.reporter = reporter
        self.library = library
        self.defaults = defaults
        self.core = core
        player.observe { [weak self] in self?.received($0) }
        reporter.onFresh = { [weak self] in self?.save() }
    }

    /// Call when a library was opened.
    func restore() async {
        guard let core = core() else { return }
        if let mode = defaults.string(forKey: "repeatMode").flatMap(PlayQueue.RepeatMode.init) {
            player.setRepeatMode(mode)
        }
        let saved = try? await core.loadPlaybackSession()
        let songs = (try? await library.songs(ids: saved?.queueTrackIds ?? [])) ?? []
        var source: PlaylistSource?
        if let playlist = saved?.sourceLabel, let songs = try? await library.songs(in: .playlist(id: playlist)),
            !songs.isEmpty
        {
            source = PlaylistSource(id: playlist, songIDs: songs.map(\.id))
        } else if let mood = saved?.sourceLabel, mood.hasPrefix("mood:") {
            // The library has no list of its songs.
            source = PlaylistSource(id: mood, songIDs: songs.map(\.id))
        }
        guard self.core() === core else { return }
        defer { isReady = true }
        guard let saved, player.queue.current == nil,
            let (queue, isSameSong) = PlayQueue.restored(
                songIDs: saved.queueTrackIds, currentIndex: Int(saved.currentIndex),
                shuffleOrder: saved.shuffleOrder.map(Int.init), endless: saved.endlessIndices.map(Int.init),
                added: defaults.integer(forKey: "addedSongs"),
                keeping: Set(songs.map(\.id)))
        else { return }
        reporter.resuming = isSameSong ? saved.activePlay : nil
        player.restore(queue, songs: songs, position: isSameSong ? Double(saved.positionMs) / 1000 : 0, source: source)
    }

    func save() {
        guard isReady, let core = core() else { return }
        lastSave = .now
        let queue = player.queue.saved
        defaults.set(player.queue.addedCount, forKey: "addedSongs")
        let session = FfiPersistedPlaybackSession(
            queueTrackIds: queue.songIDs, currentIndex: UInt32(queue.currentIndex),
            positionMs: UInt64(max(0, player.position) * 1000), isPlaying: player.state == .playing,
            sourceLabel: player.source?.id,
            updatedAt: Int64(Date.now.timeIntervalSince1970), shuffleOrder: queue.shuffleOrder.map(UInt32.init),
            endlessIndices: queue.endless.map(UInt32.init), pickIndices: [], activePlay: reporter.counter.snapshot)
        // One after the other, so that the newest is the last.
        let previous = writing
        writing = Task {
            await previous?.value
            try? await core.savePlaybackSession(session: session)
        }
    }

    func finishSaving() async { await writing?.value }

    /// Stops the music before the library is closed. The queue goes with the library.
    func close() async {
        isReady = false
        player.close()
        defaults.removeObject(forKey: "addedSongs")
        await finishSaving()
    }

    private func received(_ change: PlayerService.Change) {
        switch change {
        case .song, .seeked: save()
        case .state: if player.state == .paused { save() }
        case .queue:
            defaults.set(player.queue.repeatMode.rawValue, forKey: "repeatMode")
            save()
        case .moved: if ContinuousClock.now - lastSave >= .seconds(10) { save() }
        }
    }
}
