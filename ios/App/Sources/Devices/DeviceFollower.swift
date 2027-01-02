import Foundation
import SoulbeetCore

/// Takes up control of the device that plays, and goes on to the next one when the music does. Only when the
/// listener wants that, and never while something is heard on the iPhone.
@MainActor
final class DeviceFollower {
    var isOnScreen = false { didSet { if isOnScreen { look() } } }

    private var left = LeftDevices()
    private let devices: DeviceService
    private let remote: RemotePlayer
    private let mover: MusicMover
    private let player: PlayerService
    private let settings: AppSettings
    /// A speaker, a preview or another app. Control would end its sound.
    private let isTaken: () -> Bool

    /// Create it after `remote`, which has to hear the news first.
    init(
        devices: DeviceService, remote: RemotePlayer, mover: MusicMover, player: PlayerService, settings: AppSettings,
        isTaken: @escaping () -> Bool
    ) {
        self.devices = devices
        self.remote = remote
        self.mover = mover
        self.player = player
        self.settings = settings
        self.isTaken = isTaken
        devices.observe { [weak self] in
            if case .state(let state) = $0 { self?.left.hear(state) }
            self?.look()
        }
        remote.onTurn = { [weak self] in self?.turned($0) }
        follow({ settings.followsDevices }) { [weak self] isOn in
            if isOn { self?.look() } else if self?.remote.isFollowing == true { self?.remote.stopControlling(.musicMoved) }
        }
    }

    private func turned(_ turn: RemotePlayer.Turn) {
        switch turn {
        case .left(let id): left.leave(id, active: devices.activeID == devices.ownID ? nil : devices.activeID)
        case .chosen, .playsHere: left = LeftDevices()
        case .musicMoved: break
        }
    }

    private func look() {
        // Only right after connecting, nobody is there.
        guard settings.followsDevices, devices.reach == .connected, !devices.devices.isEmpty, mover.open == nil, mover.question == nil
        else { return }
        let active = devices.devices.first { $0.deviceId == devices.activeID }
        let next = active.flatMap { left.contains($0.deviceId) || !$0.hasMusicPlaying ? nil : $0.deviceId }
        if let device = remote.device {
            // What is shown stays until the next device has answered.
            guard remote.isFollowing, device.deviceId != devices.activeID, active?.snapshot?.receipt?.settled != false else { return }
            if let next { remote.control(next, isFollowing: true) } else { remote.stopControlling(.musicMoved) }
        } else if let next, isOnScreen, !player.isActive, !player.isHeld, !devices.loadingMusic, !isTaken() {
            remote.control(next, isFollowing: true)
        }
    }
}

extension FfiConnectDevice {
    fileprivate var hasMusicPlaying: Bool { snapshot.map { $0.isPlaying && songThere(snapshot: $0) != nil } ?? false }
}

/// Devices that the listener has left. None of them takes the iPhone back, also after a break, until it was
/// active and has stopped being so.
struct LeftDevices {
    private var wasActive: [String: Bool] = [:]

    func contains(_ id: String) -> Bool { wasActive[id] != nil }

    /// The controlled device, and the one that is active now. Both can be gone from the list.
    mutating func leave(_ id: String, active: String?) {
        for id in Set([id, active].compactMap(\.self)) where wasActive[id] == nil { wasActive[id] = id == active }
    }

    mutating func hear(_ state: FfiConnectState) {
        let here = state.connected ? Set(state.devices.map(\.deviceId)) : []
        for (id, was) in wasActive {
            let isActive = here.contains(id) && id == state.activeDeviceId
            wasActive[id] = was && !isActive && here.contains(id) ? nil : isActive
        }
    }
}
