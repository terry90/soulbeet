import AVFoundation
import MediaPlayer
import SoulbeetCore
import UIKit

enum InterruptionAction { case pause, resume, nothing }

func interruptionAction(_ info: [AnyHashable: Any], wasPlaying: Bool) -> InterruptionAction {
    let type = (info[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init)
    switch type {
    case .began: return .pause
    case .ended:
        let options = AVAudioSession.InterruptionOptions(rawValue: info[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0)
        return wasPlaying && options.contains(.shouldResume) ? .resume : .nothing
    default: return .nothing
    }
}

/// Headphones that go away must not turn the speaker on.
func pausesForRouteChange(_ info: [AnyHashable: Any]) -> Bool {
    (info[AVAudioSessionRouteChangeReasonKey] as? UInt) == AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue
}

func nowPlayingInfo(_ song: FfiTrack, duration: Double, position: Double, isPlaying: Bool) -> [String: Any] {
    [
        MPMediaItemPropertyTitle: song.title,
        MPMediaItemPropertyArtist: song.artistName,
        MPMediaItemPropertyAlbumTitle: song.albumName,
        MPMediaItemPropertyPlaybackDuration: duration,
        MPNowPlayingInfoPropertyElapsedPlaybackTime: position,
        MPNowPlayingInfoPropertyPlaybackRate: isPlaying ? 1.0 : 0.0,
        MPNowPlayingInfoPropertyDefaultPlaybackRate: 1.0,
        MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue,
    ]
}

/// iOS calls this closure on its own thread, so it must not belong to the main actor.
func lockScreenArtwork(_ image: UIImage) -> MPMediaItemArtwork {
    MPMediaItemArtwork(boundsSize: image.size) { @Sendable _ in image }
}

/// The lock screen, Control Center, headphones and calls.
@MainActor
final class SystemControls {
    enum Command: Equatable { case play, pause, toggle, next, previous, seek(Double) }

    private let player: PlayerService
    private let artwork: ArtworkStore
    private let shown: () -> any ShownPlayer
    private let silent: SilentTrack?
    /// Runs a press, at once or when the speaker is reached.
    private let run: (@escaping @MainActor () -> Void) -> Void
    private let publish: ([String: Any]?) -> Void
    private let clock: () -> UInt64
    /// What iOS knows, and since when it counts on by itself.
    private var told: (music: Music, position: Double, at: UInt64)?
    private struct Music: Equatable {
        let song: FfiTrack
        let duration: Double
        let isPlaying: Bool
    }
    /// The iPhone's own player tells its changes itself.
    private struct Moment: Equatable {
        var music: Music?
        var position = 0.0
        var isElsewhere = false
    }
    private var cover: (id: String, image: MPMediaItemArtwork)?
    private var wasPlaying = false
    private var notifications: [any NSObjectProtocol] = []

    init(
        player: PlayerService, artwork: ArtworkStore, shown: (() -> any ShownPlayer)? = nil, silent: SilentTrack? = nil,
        run: @escaping (@escaping @MainActor () -> Void) -> Void = { $0() },
        clock: @escaping () -> UInt64 = runningMilliseconds,
        publish: @escaping ([String: Any]?) -> Void = { MPNowPlayingInfoCenter.default().nowPlayingInfo = $0 }
    ) {
        self.player = player
        self.artwork = artwork
        self.shown = shown ?? { player }
        self.silent = silent
        self.run = run
        self.clock = clock
        self.publish = publish
        player.observe { [weak self] change in
            switch change {
            case .song, .state, .seeked: self?.update()
            case .moved, .queue: break
            }
        }
        follow({ [weak self] in self?.moment }) { [weak self] _ in self?.update(isTick: true) }
        addCommands()
        on(AVAudioSession.interruptionNotification) { $0.interrupted($1) }
        on(AVAudioSession.routeChangeNotification) {
            if pausesForRouteChange($1), !$0.player.isElsewhere { $0.player.pauseForSystem() }
            $0.silent?.look()
        }
    }

    func interrupted(_ info: [AnyHashable: Any]) {
        silent?.interrupted(info)
        // A call does not need the speaker.
        if player.isElsewhere { return wasPlaying = false }
        switch interruptionAction(info, wasPlaying: wasPlaying) {
        case .pause:
            // The player itself can notice the call first.
            wasPlaying = player.isActive || player.isHeld || player.wasStoppedBySystem
            player.pauseForSystem()
        case .resume:
            wasPlaying = false
            player.resume()
        case .nothing:
            wasPlaying = false
        }
    }

    func press(_ command: Command) {
        run { [weak self] in
            guard let music = self?.shown() else { return }
            switch command {
            case .play: music.setPlaying(true)
            case .pause: music.setPlaying(false)
            case .toggle: music.togglePlay()
            case .next: music.next()
            case .previous: music.previous()
            case .seek(let seconds): music.seek(to: seconds)
            }
        }
    }

    // MARK: -

    private var moment: Moment {
        let shown = shown()
        guard shown !== player else { return Moment() }
        return Moment(music: music(of: shown), position: shown.position, isElsewhere: true)
    }

    private func music(of shown: any ShownPlayer) -> Music? {
        guard let song = shown.currentSong else { return nil }
        let isAway = (shown as? RemotePlayer)?.isAway ?? false
        return Music(song: song, duration: shown.duration, isPlaying: shown.state == .playing && !isAway)
    }

    /// iOS counts the seconds by itself, so a tick is news only when the place is another one.
    private func update(isTick: Bool = false) {
        let shown = shown()
        guard let music = music(of: shown) else {
            told = nil
            return publish(nil)
        }
        let song = music.song
        let position = shown.position
        if isTick, let told, told.music == music {
            let passed = music.isPlaying ? Double(clock() - told.at) / 1000 : 0
            if abs(told.position + passed - position) < 2 { return }
        }
        told = (music, position, clock())
        var info = nowPlayingInfo(song, duration: music.duration, position: position, isPlaying: music.isPlaying)
        if let cover, cover.id == song.coverArtId { info[MPMediaItemPropertyArtwork] = cover.image }
        publish(info)
        guard let id = song.coverArtId, cover?.id != id else { return }
        Task {
            guard let image = await artwork.image(id: id, points: 600, scale: 1), self.shown().currentSong?.coverArtId == id,
                cover?.id != id
            else { return }
            cover = (id, lockScreenArtwork(image))
            update()
        }
    }

    private func addCommands() {
        let commands = MPRemoteCommandCenter.shared()
        func add(_ command: MPRemoteCommand, _ action: Command) {
            command.isEnabled = true
            command.addTarget { @Sendable [weak self] _ in
                DispatchQueue.main.async { self?.press(action) }
                return .success
            }
        }
        add(commands.playCommand, .play)
        add(commands.pauseCommand, .pause)
        add(commands.togglePlayPauseCommand, .toggle)
        add(commands.nextTrackCommand, .next)
        add(commands.previousTrackCommand, .previous)
        commands.changePlaybackPositionCommand.isEnabled = true
        commands.changePlaybackPositionCommand.addTarget { @Sendable [weak self] event in
            guard let seconds = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime else {
                return .commandFailed
            }
            DispatchQueue.main.async { self?.press(.seek(seconds)) }
            return .success
        }
        for command in [
            commands.stopCommand, commands.skipForwardCommand, commands.skipBackwardCommand, commands.seekForwardCommand,
            commands.seekBackwardCommand, commands.changePlaybackRateCommand, commands.changeRepeatModeCommand,
            commands.changeShuffleModeCommand, commands.ratingCommand, commands.likeCommand, commands.dislikeCommand,
            commands.bookmarkCommand,
        ] { command.isEnabled = false }
    }

    private func on(_ name: Notification.Name, _ action: @escaping @MainActor (SystemControls, [AnyHashable: Any]) -> Void) {
        notifications.append(
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                nonisolated(unsafe) let info = note.userInfo ?? [:]
                MainActor.assumeIsolated { if let self { action(self, info) } }
            })
    }
}
