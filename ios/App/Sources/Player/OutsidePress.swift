import Foundation

/// Presses on the Lock Screen and in Control Center for music that plays elsewhere.
/// After a longer pause, iOS has put the app to sleep, and the speaker or device has to be reached again first.
@MainActor
final class OutsidePress {
    var isOnScreen = true

    private let player: PlayerService
    private let cast: CastService
    private let devices: DeviceService
    private let remote: RemotePlayer
    private let silent: SilentTrack
    private let limits: (look: Duration, answer: Duration, end: Duration)
    private var last: Task<Void, Never>?

    init(
        player: PlayerService, cast: CastService, devices: DeviceService, remote: RemotePlayer, silent: SilentTrack,
        limits: (look: Duration, answer: Duration, end: Duration) = (.milliseconds(500), .seconds(10), .seconds(1))
    ) {
        self.player = player
        self.cast = cast
        self.devices = devices
        self.remote = remote
        self.silent = silent
        self.limits = limits
    }

    private var name: String? { remote.device?.name ?? cast.speaker.map { shortName($0.name) } }

    private var isReached: Bool {
        if remote.device != nil { return !remote.isAway }
        if case .reconnecting = cast.state { return false }
        return true
    }

    func run(_ action: @escaping @MainActor () -> Void) {
        guard !isOnScreen, name != nil, !silent.isPlaying || !isReached else { return action() }
        let time = BackgroundTime("controls")
        let previous = last
        last = Task {
            await previous?.value
            // Only now iOS tells whether the line is still there.
            try? await Task.sleep(for: limits.look)
            if !isReached { if remote.device != nil { devices.wake() } else { cast.lookAgain() } }
            let end = ContinuousClock.now + limits.answer
            while !isReached, ContinuousClock.now < end { try? await Task.sleep(for: limits.look / 5) }
            if isReached { action() } else if let name { player.tell(notReachedText(name)) }
            // The press itself has to leave, too.
            try? await Task.sleep(for: limits.end)
            time.end()
        }
    }
}
