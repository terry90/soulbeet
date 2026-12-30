import Foundation
import SoulbeetCore

/// Milliseconds since the iPhone was started. Counts sleep, and nobody can set it.
func runningMilliseconds() -> UInt64 { clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) / 1_000_000 }

/// Music that other devices send here, and the answer they wait for. The core has the rules for it.
@MainActor
final class ArrivingMusic {
    /// Whether the music that arrives was asked for on this iPhone.
    var isAskedHere: () -> Bool = { false }
    /// Music arrives, so a move from here has lost its meaning.
    var onArrival: () -> Void = {}

    private let arrivals = FfiMoveArrivals()
    /// Songs that are looked up for an earlier turn must not start.
    private(set) var turn = 0 {
        didSet { devices.loadingMusic = false }
    }
    /// Songs that were added to an earlier queue do not belong into the new one.
    private var queueTurn = 0
    private var adding: Task<Void, Never>?
    private var isActive = false

    private let devices: DeviceService
    private let player: PlayerService
    private let reporter: PlayReporter
    private let clock: () -> UInt64
    private let core: () -> (any SessionCore)?

    init(
        devices: DeviceService, player: PlayerService, reporter: PlayReporter,
        clock: @escaping () -> UInt64 = runningMilliseconds, core: @escaping () -> (any SessionCore)?
    ) {
        self.devices = devices
        self.player = player
        self.reporter = reporter
        self.clock = clock
        self.core = core
        devices.onMusic = { [weak self] command, _ in self?.receive(command) }
        devices.receipt = { [weak self] in self?.answer() }
        devices.observe { [weak self] in if case .state(let state) = $0 { self?.received(state) } }
        player.observe { [weak self] in
            guard let self, case .state = $0, self.isActive != self.player.isActive else { return }
            self.isActive = self.player.isActive
            // Somebody pressed Play here meanwhile. The end of a preview is nobody's choice.
            if self.isActive, !self.player.isHeld { musicChosen() }
        }
    }

    /// The listener chose something here. Songs still being looked up must not start.
    func musicChosen() { turn += 1 }

    /// Music of a device that is away, as if it had sent it.
    func take(_ music: FfiPlaybackSnapshot, from id: String) {
        receive(.transferPlayback(fromDeviceId: id, snapshot: music, moveId: nil))
        arrivals.askedHere()
    }

    /// Call when the account changes.
    func close() {
        turn += 1
        queueTurn += 1
        arrivals.forget()
    }

    private func receive(_ command: FfiConnectCommand) {
        switch command {
        case .pause: turn += 1
        case .transferPlayback(_, let music, let move):
            guard arrivals.take(moveId: move, sent: music, nowMs: clock()) else { return }
            if isAskedHere() { arrivals.askedHere() }
            onArrival()
            let start = arrivingMusicStartsAtMs(
                snapshot: music, moveId: move, nowMs: Int64(Date.now.timeIntervalSince1970 * 1000))
            let ids = music.queueSongIds.isEmpty ? [music.songId].compactMap(\.self) : music.queueSongIds
            load(
                ids, at: Int(music.queueIndex), seconds: Double(start) / 1000, isPlaying: music.isPlaying,
                play: music.activePlay, endless: music.queueEndless
            ) { ids, index, endless in
                PlayQueue(
                    arriving: ids, at: index, shuffled: music.shuffle, repeatMode: PlayQueue.RepeatMode(music.repeatMode),
                    endless: endless)
            }
        case .loadQueue(let ids, let index, let start, let isPlaying):
            load(ids, at: Int(index), seconds: Double(start) / 1000, isPlaying: isPlaying) { [player] ids, index, _ in
                var queue = PlayQueue(
                    arriving: ids, at: index, shuffled: false, repeatMode: player.queue.repeatMode)
                queue.setShuffled(player.queue.isShuffled)
                return queue
            }
        case .enqueueNext(let ids, _): add(ids) { $0.playNext($1) }
        case .enqueueLast(let ids): add(ids) { $0.addAtTheEnd($1) }
        case .replaceUpcoming(let ids): add(ids) { $0.replaceUpcoming($1) }
        default: break
        }
    }

    private func load(
        _ ids: [String], at index: Int, seconds: Double, isPlaying: Bool, play: FfiActiveDiscoveryPlay? = nil,
        endless: [Bool] = [], queue: @escaping ([String], Int, [Bool]) -> PlayQueue
    ) {
        turn += 1
        queueTurn += 1
        let turn = turn
        guard ids.indices.contains(index) else { return }
        devices.loadingMusic = true
        Task {
            defer { if turn == self.turn { devices.loadingMusic = false } }
            let found = await lookUp(ids) { turn == self.turn }
            guard turn == self.turn else { return }
            // Without an answer, the other device keeps the music and says so.
            guard found[ids[index]] != nil else { return player.tell("This song could not be found.") }
            let known = ids.filter { found[$0] != nil }
            let marks = zip(ids, endless).filter { found[$0.0] != nil }.map(\.1)
            let place = ids[..<index].count { found[$0] != nil }
            reporter.resuming = play
            player.load(
                queue(known, place, marks), songs: Array(found.values), position: seconds,
                isPlaying: isPlaying && !arrivals.holds())
            if known.count < ids.count { player.tell("Some songs could not be found.") }
        }
    }

    private func add(_ ids: [String], _ change: @escaping (PlayerService, [FfiTrack]) -> Void) {
        let queueTurn = queueTurn
        let previous = adding
        adding = Task {
            await previous?.value
            let found = await lookUp(ids) { queueTurn == self.queueTurn }
            guard queueTurn == self.queueTurn else { return }
            change(player, ids.compactMap { found[$0] })
        }
    }

    /// Songs that are newer than the last sync come from the server.
    private func lookUp(_ ids: [String], while isWanted: () -> Bool) async -> [String: FfiTrack] {
        guard let core = core(), let known = try? await core.getTracksByIds(ids: Array(Set(ids))) else { return [:] }
        var found = Dictionary(known.map { ($0.id, $0) }) { first, _ in first }
        var missing = Array(Set(ids).subtracting(found.keys))
        while !missing.isEmpty, !player.isOffline, isWanted() {
            let some = missing.prefix(6)
            missing.removeFirst(some.count)
            await withTaskGroup(of: FfiTrack?.self) { group in
                for id in some { group.addTask { try? await core.syncSongById(songId: id) } }
                for await song in group { if let song { found[song.id] = song } }
            }
        }
        return found
    }

    // MARK: The answer

    private func answer() -> FfiMoveReceipt? {
        arrivals.answer(
            songId: player.queue.current?.songID, playing: player.state == .playing, held: player.state == .paused)
    }

    private func received(_ state: FfiConnectState) {
        let song = player.queue.current?.songID
        if !state.connected {
            if arrivals.lost(songId: song, playing: player.state == .playing, starts: player.state == .loading) {
                player.pause()
            }
        } else if !state.devices.isEmpty,
            arrivals.back(songId: song, here: devices.ownID, devices: state.devices, nowMs: clock())
        {
            player.resume()
        }
    }
}
