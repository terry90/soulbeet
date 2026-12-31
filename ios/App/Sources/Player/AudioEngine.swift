import AVFoundation
import SoulbeetCore

enum EngineEvent: Equatable {
    case playing
    /// Loading, or the connection is too slow.
    case waiting
    /// Not asked for: iOS stopped the sound.
    case paused
    /// Not asked for: somebody started the speaker again.
    case resumed
    case moved
    /// Songs that ended while the app slept. `heard`: how far the next one is, which begins after this.
    case passed([PassedSong], heard: Double)
    /// The next song began by itself.
    case started(UUID)
    case finished(UUID)
    case failed(UUID)
    /// iOS lost every song. Load again.
    case reset
}

/// A song for an engine. Its source can hold the key of the music server, so it never describes itself.
struct EngineSong: CustomStringConvertible, CustomReflectable {
    /// The attempt that events belong to.
    let id: UUID
    let source: FfiPlaybackSource
    let song: FfiTrack
    /// In the queue.
    let place: Int
    /// Up to 1, to balance loud songs.
    var volume: Float = 1

    var description: String { "EngineSong(\(song.id))" }
    var customMirror: Mirror { Mirror(self, children: []) }
}

extension FfiPlaybackSource {
    /// A speaker has it already, and nobody asked for its address.
    var isUnknown: Bool { if case .streamUrl("", _, _, _) = self { true } else { false } }
}

/// Plays one song and holds the ones that follow.
@MainActor
protocol AudioEngine: AnyObject {
    var onEvent: ((EngineEvent) -> Void)? { get set }
    var position: Double { get }
    var duration: Double? { get }
    /// How many songs it wants to hold after the one that plays.
    var ahead: Int { get }
    /// Replaces everything. Does not start by itself.
    func load(_ song: EngineSong, at seconds: Double) throws
    /// All songs that follow, in order. After an error, it holds none.
    func setUpcoming(_ songs: [EngineSong]) throws
    /// To the first of them.
    func skipToNext()
    func play()
    func pause()
    func seek(to seconds: Double)
    func stop()
    /// Of a song that it holds.
    func setVolume(_ volume: Float, of id: UUID)
}

#if targetEnvironment(simulator)
    let loudest: Float = 0.1
#else
    let loudest: Float = 1
#endif

extension AVAudioSession {
    /// Tells iOS that this is music, for AirPlay.
    func openForMusic() throws {
        try setCategory(.playback, mode: .default, policy: .longFormAudio)
        try setActive(true)
    }
}

@MainActor
final class QueueEngine: AudioEngine {
    private struct Song {
        let item: AVPlayerItem
        let id: UUID
        var volume: Float
        var watch: NSKeyValueObservation?
    }

    var onEvent: ((EngineEvent) -> Void)?
    private var player = AVQueuePlayer()
    private var current: Song?
    private var next: Song?
    private var seeks = 0
    private var watches: [NSKeyValueObservation] = []
    private var timer: Any?
    private var notifications: [any NSObjectProtocol] = []
    private let storage: DownloadStorage
    let ahead = 1
    /// Of the song that plays, up to 1.
    var volume: Float { player.volume / loudest }

    init(storage: DownloadStorage = CoreStore().storage) {
        self.storage = storage
        watchPlayer()
        watchNotifications()
    }

    var position: Double {
        let seconds = player.currentTime().seconds
        return seconds.isFinite ? max(0, seconds) : 0
    }

    var duration: Double? {
        guard let seconds = current?.item.duration.seconds, seconds.isFinite, seconds > 0 else { return nil }
        return seconds
    }

    func load(_ song: EngineSong, at seconds: Double) throws {
        load(try makeAsset(song.source, storage: storage), id: song.id, at: seconds, volume: song.volume)
    }

    func setUpcoming(_ songs: [EngineSong]) throws {
        guard let song = songs.first else { return setNext(nil, id: nil) }
        guard song.id != next?.id else { return }
        setNext(nil, id: nil)
        setNext(try makeAsset(song.source, storage: storage), id: song.id, volume: song.volume)
    }

    func load(_ asset: AVURLAsset, id: UUID, at seconds: Double, volume: Float = 1) {
        clear()
        let song = song(asset, id, volume)
        // Before the song is ready, iOS accepts a seek only without a completion handler.
        if seconds > 0 {
            song.item.seek(to: time(seconds), toleranceBefore: .zero, toleranceAfter: .zero, completionHandler: nil)
        }
        current = song
        applyVolume()
        player.insert(song.item, after: nil)
    }

    func setNext(_ asset: AVURLAsset?, id: UUID?, volume: Float = 1) {
        if let old = next {
            next = nil
            player.remove(old.item)
        }
        guard let asset, let id, let current else { return }
        let song = song(asset, id, volume)
        guard player.canInsert(song.item, after: current.item) else { return }
        next = song
        player.insert(song.item, after: current.item)
    }

    func skipToNext() {
        guard let new = next else { return }
        current = new
        next = nil
        applyVolume()
        player.advanceToNextItem()
    }

    func setVolume(_ volume: Float, of id: UUID) {
        if current?.id == id { current?.volume = volume }
        if next?.id == id { next?.volume = volume }
        applyVolume()
    }

    private func applyVolume() { if let current { player.volume = current.volume * loudest } }

    func play() {
        do {
            try AVAudioSession.sharedInstance().openForMusic()
        } catch {
            // For example during a phone call.
            DispatchQueue.main.async { [weak self] in self?.onEvent?(.paused) }
            return
        }
        player.play()
    }

    func pause() { player.pause() }

    func seek(to seconds: Double) {
        guard let item = current?.item else { return }
        guard item.status == .readyToPlay else {
            return item.seek(
                to: time(seconds), toleranceBefore: .zero, toleranceAfter: .zero, completionHandler: nil)
        }
        seeks += 1
        player.seek(to: time(seconds), toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] _ in
            DispatchQueue.main.async { self?.seeks -= 1 }
        }
    }

    func stop() {
        clear()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    // MARK: -

    private func clear() {
        current = nil
        next = nil
        player.pause()
        player.removeAllItems()
    }

    private func time(_ seconds: Double) -> CMTime { CMTime(seconds: seconds, preferredTimescale: 600) }

    private func song(_ asset: AVURLAsset, _ id: UUID, _ volume: Float) -> Song {
        let item = AVPlayerItem(asset: asset)
        var song = Song(item: item, id: id, volume: volume)
        song.watch = item.observe(\.status) { [weak self] item, _ in
            guard item.status == .failed else { return }
            DispatchQueue.main.async { self?.failed(id) }
        }
        return song
    }

    private func failed(_ id: UUID) {
        if id == current?.id || id == next?.id { onEvent?(.failed(id)) }
    }

    private func watchPlayer() {
        player.volume = loudest
        watches = [
            player.observe(\.timeControlStatus) { [weak self] _, _ in
                DispatchQueue.main.async { self?.statusChanged() }
            },
            player.observe(\.currentItem) { [weak self] _, _ in
                DispatchQueue.main.async { self?.itemChanged() }
            },
        ]
        timer = player.addPeriodicTimeObserver(forInterval: time(0.5), queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                // While seeking, the player still reports the old place.
                if let self, self.seeks == 0, self.current != nil { self.onEvent?(.moved) }
            }
        }
    }

    private func statusChanged() {
        guard current != nil else { return }
        switch player.timeControlStatus {
        case .playing: onEvent?(.playing)
        case .waitingToPlayAtSpecifiedRate: onEvent?(.waiting)
        default: break
        }
    }

    private func itemChanged() {
        if let new = next, player.currentItem === new.item {
            current = new
            next = nil
            applyVolume()
            onEvent?(.started(new.id))
        }
        // From one song to the next, the player can keep its status and not report it again.
        if let current, player.currentItem === current.item { statusChanged() }
    }

    private func watchNotifications() {
        func on(_ name: Notification.Name, _ action: @escaping @MainActor (QueueEngine, Notification) -> Void) {
            // Delivered on the main queue, so handing it on is safe.
            notifications.append(
                NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                    nonisolated(unsafe) let note = note
                    MainActor.assumeIsolated { if let self { action(self, note) } }
                })
        }
        on(AVPlayerItem.didPlayToEndTimeNotification) { engine, note in
            if let song = engine.current, note.object as? AVPlayerItem === song.item { engine.onEvent?(.finished(song.id)) }
        }
        on(AVPlayerItem.failedToPlayToEndTimeNotification) { engine, note in
            if let song = engine.current, note.object as? AVPlayerItem === song.item { engine.onEvent?(.failed(song.id)) }
        }
        on(AVPlayer.rateDidChangeNotification) { engine, note in
            guard note.object as? AVPlayer === engine.player, engine.player.rate == 0,
                let reason = note.userInfo?[AVPlayer.rateDidChangeReasonKey] as? AVPlayer.RateDidChangeReason,
                reason == .setRateFailed || reason == .audioSessionInterrupted
            else { return }
            engine.onEvent?(.paused)
        }
        on(AVAudioSession.mediaServicesWereResetNotification) { engine, _ in
            engine.clear()
            if let timer = engine.timer { engine.player.removeTimeObserver(timer) }
            engine.player = AVQueuePlayer()
            engine.watchPlayer()
            engine.onEvent?(.reset)
        }
    }
}
