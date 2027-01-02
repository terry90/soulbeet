import Foundation
import Observation
import SoulbeetCore

/// The player of another device, controlled from here. A press shows at once, and the next report has the last word.
/// The iPhone's own queue stays as it is, paused.
@MainActor
@Observable
final class RemotePlayer: ShownPlayer {
    private(set) var device: FfiMoveEnd?
    /// Its song stays on the screen for a while, but no press reaches it.
    private(set) var isAway = false {
        didSet {
            guard isAway != oldValue else { return }
            losing?.cancel()
            isLost = false
            guard isAway else { return }
            losing = Task { [weak self, wait] in
                do { try await wait(120_000) } catch { return }
                if !Task.isCancelled { self?.isLost = true }
            }
        }
    }
    /// Away for so long that waiting for it is not worth the battery.
    private(set) var isLost = false
    /// Nobody has chosen this device, and control goes where the music goes.
    @ObservationIgnored private(set) var isFollowing = false
    enum Turn {
        /// The listener has chosen a device.
        case chosen
        /// The iPhone is back, and the music stays with the device of this id.
        case left(String)
        case playsHere
        case musicMoved
    }
    @ObservationIgnored var onTurn: (Turn) -> Void = { _ in }
    @ObservationIgnored private var losing: Task<Void, Never>?

    private(set) var queue = PlayQueue()
    private(set) var songs: [String: FfiTrack] = [:]
    private(set) var state = PlayerService.State.stopped
    private(set) var source: PlaylistSource?
    private(set) var position = 0.0
    private(set) var duration = 0.0
    private(set) var hasEndless = false
    private var inLibrary: Set<String> = []
    let canReorder = false
    var isOrderKnown: Bool { !queue.isShuffled }

    /// Where the song was at a time of the clock.
    @ObservationIgnored private var anchor = (seconds: 0.0, at: UInt64(0))
    @ObservationIgnored private var last: FfiPlaybackSnapshot?
    /// Long queues come in part. This is the place of its first song.
    @ObservationIgnored private var windowStart = 0
    /// While this runs, a report that says something else is older than the last press.
    @ObservationIgnored private var holding: Task<Void, Never>?
    @ObservationIgnored private var waiting: FfiPlaybackSnapshot?
    @ObservationIgnored private var ticking: Task<Void, Never>?
    @ObservationIgnored private var leaving: (task: Task<Void, Never>, isBack: Bool)?

    private let devices: DeviceService
    private let arriving: ArrivingMusic
    private let mover: MusicMover
    private let player: PlayerService
    private let library: LibraryStore
    private let clock: () -> UInt64
    /// Milliseconds.
    private let wait: (UInt64) async throws -> Void

    init(
        devices: DeviceService, arriving: ArrivingMusic, mover: MusicMover, player: PlayerService, library: LibraryStore,
        clock: @escaping () -> UInt64 = runningMilliseconds,
        wait: @escaping (UInt64) async throws -> Void = { try await Task.sleep(for: .milliseconds($0)) }
    ) {
        self.devices = devices
        self.arriving = arriving
        self.mover = mover
        self.player = player
        self.library = library
        self.clock = clock
        self.wait = wait
        mover.controlled = { [weak self] in
            guard let self, let device else { return nil }
            return (device, music())
        }
        mover.onArrived = { [weak self] in self?.control($0.deviceId) }
        mover.onControl = { [weak self] in self?.control($0) }
        mover.onBack = { [weak self] in self?.stopControlling(.playsHere) }
        devices.observe { [weak self] in self?.received($0) }
        // Somebody pressed Play for the iPhone itself, for example on another device.
        player.observe { [weak self] in
            if case .state = $0, let self, self.player.isActive { stopControlling(.playsHere) }
        }
        // The other device is out of reach on purpose, and downloaded songs have to play here.
        follow({ devices.reach == .offlineOnly }) { [weak self] in if $0 { self?.stopControlling(.musicMoved) } }
        follow({ library.version }) { [weak self] _ in self?.libraryChanged() }
        follow({ library.hidden }) { [weak self] in
            // Undo is still possible, so the song stays in the queue.
            if let self, state == .playing, let id = queue.current?.songID, $0.contains(id) { next() }
        }
    }

    // MARK: Control

    /// Pauses the iPhone and moves nothing. With `isFollowing`, it was not the listener who chose the device.
    func control(_ id: String, isFollowing: Bool = false) {
        guard let found = devices.devices.first(where: { $0.deviceId == id }) else {
            return player.tell(notReachedText(devices.name(of: id)))
        }
        if !isFollowing {
            arriving.musicChosen()
            onTurn(.chosen)
        }
        player.pause()
        reset()
        self.isFollowing = isFollowing
        device = FfiMoveEnd(deviceId: id, name: devices.name(of: id))
        if let music = found.snapshot { show(music) }
    }

    /// The iPhone's own queue is back, still paused. The other device plays on.
    func stopControlling() { if let device { stopControlling(.left(device.deviceId)) } }

    func stopControlling(_ turn: Turn) {
        guard device != nil else { return }
        reset()
        isFollowing = false
        device = nil
        onTurn(turn)
    }

    /// Call when the account changes.
    func close() { stopControlling(.playsHere) }

    private func reset() {
        for task in [holding, ticking, leaving?.task] { task?.cancel() }
        holding = nil
        ticking = nil
        leaving = nil
        waiting = nil
        last = nil
        isAway = false
        songs = [:]
        inLibrary = []
        source = nil
        hasEndless = false
        showNothing()
    }

    private func showNothing() {
        queue = PlayQueue()
        state = .stopped
        position = 0
        duration = 0
        anchor = (0, clock())
        windowStart = 0
        tick()
    }

    // MARK: What is shown

    func isInLibrary(_ songID: String) -> Bool { inLibrary.contains(songID) }

    /// Between two reports, too.
    var exactPosition: Double {
        guard state == .playing, !isAway else { return anchor.seconds }
        let now = clock()
        let seconds = anchor.seconds + Double(now > anchor.at ? now - anchor.at : 0) / 1000
        return duration > 0 ? min(seconds, duration) : seconds
    }

    /// After the end of the last song, which would only play again.
    var isOver: Bool {
        duration > 0 && exactPosition >= duration - 0.5 && (!isOrderKnown || queue.next(isAutomatic: false) == nil)
    }

    /// What is on the screen, for a move.
    private func music() -> FfiPlaybackSnapshot {
        var music = playbackReport(
            queue: queue, songs: songs, position: exactPosition, duration: duration, isPlaying: isActive,
            volume: last?.volume ?? 1, isEndless: hasEndless, play: last?.activePlay, receipt: nil, now: .now)
        music.movedAway = last?.movedAway ?? false
        return music
    }

    private func setPlace(_ seconds: Double) {
        anchor = (max(0, seconds), clock())
        position = exactPosition
    }

    private func tick() {
        guard state == .playing, !isAway else {
            ticking?.cancel()
            return ticking = nil
        }
        guard ticking == nil else { return }
        ticking = Task { [weak self] in
            while true {
                do { try await Task.sleep(for: .milliseconds(500)) } catch { return }
                guard let self else { return }
                position = exactPosition
            }
        }
    }

    private func show(_ music: FfiPlaybackSnapshot) {
        last = music
        waiting = nil
        hasEndless = music.endless
        let ids = music.queueSongIds.isEmpty ? [music.songId].compactMap(\.self) : music.queueSongIds
        guard !ids.isEmpty else { return showNothing() }
        var index = min(Int(music.queueIndex), ids.count - 1)
        if let id = music.songId, ids[index] != id, let place = ids.firstIndex(of: id) { index = place }
        queue.follow(
            ids, at: index, shuffled: music.shuffle, repeatMode: PlayQueue.RepeatMode(music.repeatMode),
            endless: music.queueEndless)
        windowStart = Int(music.queueWindowStart)
        state = music.isPlaying ? .playing : .paused
        duration = Double(music.durationMs) / 1000
        // The clocks of two devices can differ. Then the song counts from now on.
        let age = Date.now.timeIntervalSince1970 - Double(music.updatedAtMs) / 1000
        setPlace(Double(music.positionMs) / 1000 + (music.isPlaying && (0...5).contains(age) ? age : 0))
        let own = queue.entries.filter { !queue.isEndless($0.id) }.map(\.songID)
        if let source, !Set(own).isSubset(of: source.songIDs) { self.source = nil }
        for item in music.queueTracks where songs[item.songId] == nil && !item.title.isEmpty {
            songs[item.songId] = FfiTrack(sent: item)
        }
        if let id = music.songId, songs[id] == nil, let title = music.title {
            songs[id] = FfiTrack(
                sent: FfiConnectQueueItem(
                    songId: id, title: title, artist: music.artist ?? "", album: music.album ?? "",
                    coverArtId: music.coverArtId, durationMs: music.durationMs))
        }
        tick()
        lookUp(ids.filter { !inLibrary.contains($0) })
    }

    private func lookUp(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        Task {
            guard let found = try? await library.songs(ids: Array(Set(ids))), device != nil else { return }
            let wanted = Set(queue.entries.map(\.songID))
            for song in found where wanted.contains(song.id) {
                if songs[song.id] != song { songs[song.id] = song }
                if !inLibrary.contains(song.id) { inLibrary.insert(song.id) }
            }
        }
    }

    /// Whether only the other device knows this song.
    func isUnknown(_ songID: String) -> Bool {
        device != nil && !isInLibrary(songID) && queue.entries.contains { $0.songID == songID }
    }

    /// Call after every sync. Hearts and ratings can be new.
    func libraryChanged() { lookUp(queue.entries.map(\.songID)) }

    // MARK: What happens there

    private func received(_ news: DeviceService.News) {
        guard let device else { return }
        switch news {
        case .heard(let id, let music):
            guard id == device.deviceId else { return }
            isBack()
            heard(music)
        case .state(let state):
            guard state.connected else { return goAway(counts: false) }
            // An empty list only means that the connection is new.
            guard !state.devices.isEmpty else { return }
            guard let found = devices.devices.first(where: { $0.deviceId == device.deviceId }) else {
                return goAway(counts: true)
            }
            let name = devices.name(of: device.deviceId)
            if name != device.name { self.device?.name = name }
            if let music = found.snapshot {
                let wasAway = isAway
                isBack()
                // The list repeats old reports.
                if wasAway || music != last { heard(music) }
            } else if isAway {
                countDown(isBack: true)
            }
        }
    }

    private func heard(_ music: FfiPlaybackSnapshot) {
        guard holding != nil else { return show(music) }
        let isExpected =
            music.queueSongIds == queue.entries.map(\.songID) && Int(music.queueIndex) == queue.currentIndex
            && music.isPlaying == isActive && music.shuffle == queue.isShuffled
            && PlayQueue.RepeatMode(music.repeatMode) == queue.repeatMode && music.endless == hasEndless
            && abs(Double(music.positionMs) / 1000 - exactPosition) < 3
        guard isExpected else { return waiting = music }
        holding?.cancel()
        holding = nil
        show(music)
    }

    private func isBack() {
        leaving?.task.cancel()
        leaving = nil
        if isAway { isAway = false }
    }

    private func goAway(counts: Bool) {
        if !isAway {
            // Nobody knows whether it plays on.
            anchor = (exactPosition, clock())
            isAway = true
            // Another device becomes the active one meanwhile. That ends no control.
            isFollowing = false
            tick()
        }
        if counts {
            countDown(isBack: false)
        } else {
            leaving?.task.cancel()
            leaving = nil
        }
    }

    /// A device may be gone for a minute. One that is back and says nothing has nothing to play.
    private func countDown(isBack: Bool) {
        if let leaving, leaving.isBack == isBack { return }
        leaving?.task.cancel()
        let task = Task {
            do { try await wait(isBack ? 10_000 : 60_000) } catch { return }
            guard !Task.isCancelled, let name = device?.name else { return }
            leaving = nil
            if isBack {
                isAway = false
                last = nil
                showNothing()
            } else {
                stopControlling()
                player.tell("\(name) disconnected. You’re back on this iPhone.")
            }
        }
        leaving = (task, isBack)
    }

    // MARK: Buttons

    /// `change` shows what is expected.
    private func press(_ commands: [FfiConnectCommand], holdFor time: UInt64 = 1000, _ change: () -> Void) {
        guard let device else { return }
        guard !isAway else { return player.tell(notReachedText(device.name)) }
        change()
        position = exactPosition
        tick()
        holding?.cancel()
        holding = Task {
            do { try await wait(time) } catch { return }
            guard !Task.isCancelled else { return }
            holding = nil
            if let waiting { show(waiting) }
        }
        let sent = commands.map { devices.send($0, to: device.deviceId) }
        Task {
            var hasLeft = true
            for task in sent { hasLeft = await task.value && hasLeft }
            guard !hasLeft, self.device?.deviceId == device.deviceId else { return }
            player.tell(notReachedText(device.name))
            holding?.cancel()
            holding = nil
            if let music = waiting ?? last { show(music) }
        }
    }

    func togglePlay() {
        guard queue.current != nil else { return }
        mover.forget()
        let isActive = isActive
        press([isActive ? .pause : .play]) {
            anchor = (exactPosition, clock())
            state = isActive ? .paused : .playing
        }
    }

    func setPlaying(_ on: Bool) { if on != isActive { togglePlay() } }

    func next() {
        guard queue.current != nil else { return }
        mover.forget()
        guard isOrderKnown else { return press([.next], holdFor: 0) {} }
        press([.next]) { if queue.advance(isAutomatic: false) != nil { startAnother() } }
    }

    func previous() {
        guard queue.current != nil else { return }
        mover.forget()
        guard isOrderKnown || exactPosition > 3 else { return press([.previous], holdFor: 0) {} }
        // Another song plays by itself there. One that only begins again stays paused.
        let restarts = exactPosition > 3 || queue.currentIndex == 0 && queue.repeatMode == .off
        press(restarts && !isActive ? [.previous, .play] : [.previous]) {
            if !restarts, queue.goBack() != nil { return startAnother() }
            anchor = (0, clock())
            state = .playing
        }
    }

    func jump(to id: UUID) {
        guard id != queue.current?.id, let index = queue.entries.firstIndex(where: { $0.id == id }) else { return }
        mover.forget()
        press([.jumpToQueueIndex(index: UInt32(windowStart + index))]) {
            queue.jump(to: id)
            startAnother()
        }
    }

    func seek(to seconds: Double) {
        guard queue.current != nil else { return }
        let place = max(0, duration > 0 ? min(seconds, duration) : seconds)
        press([.seek(positionMs: milliseconds(place))]) { anchor = (place, clock()) }
    }

    func remove(_ id: UUID) { remove([id]) }

    /// A song that was dropped.
    func forget(_ songID: String) { remove(queue.entries.filter { $0.songID == songID }.map(\.id)) }

    /// The last row first, so that the places of the others stay right.
    private func remove(_ ids: [UUID]) {
        let rows = queue.entries.enumerated().filter { ids.contains($1.id) }.reversed()
        guard !rows.isEmpty else { return }
        press(rows.map { .removeFromQueue(index: UInt32(windowStart + $0.offset), songId: $0.element.songID) }) {
            let playing = queue.current?.id
            for id in ids { queue.remove(id) }
            if queue.current == nil { showNothing() } else if queue.current?.id != playing { songChanged() }
        }
    }

    func playNext(_ songs: [FfiTrack]) {
        add(songs, .enqueueNext(songIds: songs.prefix(500).map(\.id), takenOut: nil)) { $0.playNext($1) }
    }

    func addToQueue(_ songs: [FfiTrack]) {
        add(songs, .enqueueLast(songIds: songs.prefix(500).map(\.id))) { $0.append($1, asAdded: true) }
    }

    private func add(_ new: [FfiTrack], _ command: FfiConnectCommand, _ change: (inout PlayQueue, [String]) -> Void) {
        guard !new.isEmpty else { return }
        press([command]) {
            learn(new)
            let wasEmpty = queue.current == nil
            change(&queue, new.prefix(500).map(\.id))
            // So that the next report does not end the mix or mood.
            if !wasEmpty { source?.songIDs += new.map(\.id) }
            guard wasEmpty else { return }
            state = .paused
            songChanged()
        }
    }

    /// Only the iPhone's own queue can be put in order.
    func move(fromOffsets source: IndexSet, toOffset target: Int, claims: Bool) {}

    /// The new order comes with the next report.
    func setShuffled(_ on: Bool) {
        press([.setShuffle(enabled: on)]) { followOwn(shuffled: on, repeatMode: queue.repeatMode) }
    }

    func setRepeatMode(_ mode: PlayQueue.RepeatMode) {
        press([.setRepeat(mode: mode.shared)]) { queue.repeatMode = mode }
    }

    private func followOwn(shuffled: Bool, repeatMode: PlayQueue.RepeatMode) {
        queue.follow(
            queue.entries.map(\.songID), at: queue.currentIndex ?? 0, shuffled: shuffled, repeatMode: repeatMode,
            endless: queue.entries.map { queue.isEndless($0.id) })
    }

    func setEndless(_ on: Bool) {
        press([.setEndless(enabled: on)]) {
            hasEndless = on
            if !on { queue.removeEndless() }
        }
    }

    /// How often `play` was called.
    @ObservationIgnored private(set) var starts = 0

    /// Starts songs on the other device.
    func play(
        _ new: [FfiTrack], at index: Int, shuffled: Bool, source: PlaylistSource? = nil, from seconds: Double = 0
    ) {
        guard !new.isEmpty else { return }
        starts += 1
        mover.forget()
        let index = shuffled ? Int.random(in: new.indices) : min(max(index, 0), new.count - 1)
        // As much as one message may hold.
        let first = min(max(0, index - 100), max(0, new.count - 500))
        let sent = Array(new[first...].prefix(500))
        let ids = sent.map(\.id)
        press(
            [
                .setShuffle(enabled: shuffled),
                .loadQueue(
                    songIds: ids, startIndex: UInt32(index - first), startPositionMs: milliseconds(seconds),
                    autoplay: true),
            ], holdFor: 4000
        ) {
            learn(sent)
            queue.follow(ids, at: index - first, shuffled: shuffled, repeatMode: queue.repeatMode)
            windowStart = 0
            self.source = source
            state = .loading
            songChanged()
            anchor = (seconds, clock())
        }
    }

    private func learn(_ new: [FfiTrack]) {
        songs.merge(new.map { ($0.id, $0) }) { $1 }
        inLibrary.formUnion(new.map(\.id))
    }

    private func startAnother() {
        state = .playing
        songChanged()
    }

    private func songChanged() {
        anchor = (0, clock())
        duration = Double(currentSong?.durationSecs ?? 0)
    }
}

extension FfiTrack {
    /// A song that only another device knows.
    fileprivate init(sent item: FfiConnectQueueItem) {
        self.init(
            id: item.songId, title: item.title, artistId: nil, artistName: item.artist, albumId: nil,
            albumName: item.album, trackNumber: nil, discNumber: nil, durationSecs: Int64(item.durationMs / 1000),
            year: nil, genre: nil, bitRate: nil, suffix: nil, contentType: nil, sizeBytes: nil,
            coverArtId: item.coverArtId, path: nil, starred: false, userRating: 0, playCount: 0, lastPlayedAt: nil,
            musicbrainzId: nil, isDiscovery: false, rgTrackGain: nil, rgAlbumGain: nil, rgTrackPeak: nil,
            rgAlbumPeak: nil, updatedAt: 0, isLossless: false)
    }
}
