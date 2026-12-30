import AVFoundation
import SoulbeetCore

/// Lets one preview be heard, apart from the player of the music. Every call names its attempt.
@MainActor
protocol ClipOutput: AnyObject {
    var onReport: (UInt64, FfiClipReport) -> Void { get set }
    /// Between the player and the ear, in milliseconds.
    var delay: UInt64 { get }
    /// Without a sound. Reports when it could be heard at once.
    func load(_ address: URL, attempt: UInt64)
    /// Takes the sound of this iPhone. False when iOS does not allow it, for example during a call.
    func open() -> Bool
    func play(_ attempt: UInt64)
    /// Lets go of everything the attempt had. A newer one stays.
    func stop(_ attempt: UInt64)
    /// Gives the sound of this iPhone back to other apps, if `open` took it.
    func close()
}

/// The names of what the sound comes out of. Another name is another output, whatever reason iOS gives.
@MainActor
private func currentOutputs() -> [String] { AVAudioSession.sharedInstance().currentRoute.outputs.map(\.uid).sorted() }

/// Streams, and keeps nothing. iOS shows no media controls for it.
final class ClipPlayer: ClipOutput {
    private struct Clip {
        let attempt: UInt64
        let player: AVPlayer
        let item: AVPlayerItem
        var watches: [NSKeyValueObservation] = []
        var timer: Any?
        var isPrepared = false
    }

    var onReport: (UInt64, FfiClipReport) -> Void = { _, _ in }
    private var clip: Clip?
    private var outputs: [String] = []
    private var isOpen = false
    private var notifications: [any NSObjectProtocol] = []

    init() { watchNotifications() }

    var delay: UInt64 {
        let audio = AVAudioSession.sharedInstance()
        return UInt64(max(0, (audio.outputLatency + audio.ioBufferDuration) * 1000))
    }

    func load(_ address: URL, attempt: UInt64) {
        let item = AVPlayerItem(asset: AVURLAsset(url: address))
        let player = AVPlayer(playerItem: item)
        // It starts at once when it is told to, or not at all.
        player.automaticallyWaitsToMinimizeStalling = false
        player.allowsExternalPlayback = false
        player.volume = loudest
        outputs = currentOutputs()
        clip = Clip(attempt: attempt, player: player, item: item)
        let look: @Sendable () -> Void = { [weak self] in DispatchQueue.main.async { self?.look(attempt) } }
        clip?.watches = [
            player.observe(\.status) { _, _ in look() },
            item.observe(\.status) { _, _ in look() },
            item.observe(\.isPlaybackLikelyToKeepUp) { _, _ in look() },
            item.observe(\.isPlaybackBufferFull) { _, _ in look() },
        ]
        look()
    }

    func open() -> Bool {
        do { try AVAudioSession.sharedInstance().openForMusic() } catch { return false }
        isOpen = true
        // Opening can choose another output by itself.
        outputs = currentOutputs()
        return true
    }

    func play(_ attempt: UInt64) {
        guard let clip, clip.attempt == attempt, clip.timer == nil else { return }
        let step = CMTime(value: 1, timescale: 50)
        self.clip?.timer = clip.player.addPeriodicTimeObserver(forInterval: step, queue: .main) { [weak self] time in
            MainActor.assumeIsolated { self?.moved(attempt, to: time.seconds) }
        }
        clip.player.playImmediately(atRate: 1)
    }

    func stop(_ attempt: UInt64) {
        guard let old = clip, old.attempt == attempt else { return }
        clip = nil
        old.player.pause()
        if let timer = old.timer { old.player.removeTimeObserver(timer) }
        old.player.replaceCurrentItem(with: nil)
    }

    func close() {
        guard isOpen else { return }
        isOpen = false
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    // MARK: -

    private func look(_ attempt: UInt64) {
        guard let clip, clip.attempt == attempt else { return }
        if clip.item.status == .failed || clip.player.status == .failed { return onReport(attempt, .failed) }
        guard !clip.isPrepared, clip.item.status == .readyToPlay, clip.player.status == .readyToPlay,
            clip.item.isPlaybackLikelyToKeepUp || clip.item.isPlaybackBufferFull
        else { return }
        self.clip?.isPrepared = true
        clip.player.preroll(atRate: 1) { [weak self] _ in
            DispatchQueue.main.async { self?.report(attempt, .ready) }
        }
    }

    /// Only a place that moves on shows that there is sound.
    private func moved(_ attempt: UInt64, to seconds: Double) {
        guard let clip, clip.attempt == attempt, seconds > 0, let timer = clip.timer else { return }
        clip.player.removeTimeObserver(timer)
        self.clip?.timer = nil
        onReport(attempt, .sounding)
    }

    private func report(_ attempt: UInt64, _ report: FfiClipReport) {
        if clip?.attempt == attempt { onReport(attempt, report) }
    }

    private func watchNotifications() {
        func on(_ name: Notification.Name, _ action: @escaping @MainActor (ClipPlayer, Clip, Notification) -> Void) {
            // Delivered on the main queue, so handing it on is safe.
            notifications.append(
                NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                    nonisolated(unsafe) let note = note
                    MainActor.assumeIsolated { if let self, let clip = self.clip { action(self, clip, note) } }
                })
        }
        func ofItem(_ name: Notification.Name, _ report: FfiClipReport) {
            on(name) { if $2.object as? AVPlayerItem === $1.item { $0.onReport($1.attempt, report) } }
        }
        ofItem(AVPlayerItem.didPlayToEndTimeNotification, .ended)
        ofItem(AVPlayerItem.failedToPlayToEndTimeNotification, .failed)
        ofItem(AVPlayerItem.playbackStalledNotification, .failed)
        on(AVPlayer.rateDidChangeNotification) { this, clip, note in
            guard note.object as? AVPlayer === clip.player, clip.player.rate == 0 else { return }
            switch note.userInfo?[AVPlayer.rateDidChangeReasonKey] as? AVPlayer.RateDidChangeReason {
            case .setRateFailed?: this.onReport(clip.attempt, .failed)
            case .audioSessionInterrupted?: this.onReport(clip.attempt, .interrupted)
            default: break
            }
        }
        on(AVAudioSession.interruptionNotification) { this, clip, note in
            guard interruptionAction(note.userInfo ?? [:], wasPlaying: false) == .pause else { return }
            this.onReport(clip.attempt, .interrupted)
        }
        on(AVAudioSession.routeChangeNotification) { this, clip, _ in
            if currentOutputs() != this.outputs { this.onReport(clip.attempt, .interrupted) }
        }
        on(AVAudioSession.mediaServicesWereResetNotification) { this, clip, _ in this.onReport(clip.attempt, .interrupted) }
    }
}
