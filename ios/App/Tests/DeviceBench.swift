import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// The app's parts that deal with other devices. "me" is this iPhone, "kitchen" is another device.
@MainActor
final class DeviceBench {
    let bench: PlayerBench
    let devices: DeviceService
    let arriving: ArrivingMusic
    let mover: MusicMover
    let remote: RemotePlayer
    /// Milliseconds.
    var clock: UInt64 = 1_000_000
    /// How much faster than in the app the waits are.
    var speed: UInt64 = 50
    var core: FakeCore { bench.core }
    var player: PlayerService { bench.player }
    var engine: FakeEngine { bench.engine }

    init(songs: [FfiTrack] = ["a", "b", "c", "d", "e"].map { .fake($0) }) async throws {
        bench = try await PlayerBench(songs: songs)
        devices = DeviceService(
            session: bench.session, sync: bench.sync, player: bench.player, reporter: bench.reporter,
            connection: bench.connection, ownID: "me", reportDelay: .milliseconds(20), interval: .seconds(5),
            linger: .milliseconds(150))
        weak var owner: DeviceBench?
        let session = bench.session
        arriving = ArrivingMusic(
            devices: devices, player: bench.player, reporter: bench.reporter, clock: { owner?.clock ?? 0 }
        ) { session.core }
        // Ten seconds take 0.2.
        mover = MusicMover(
            devices: devices, arriving: arriving, player: bench.player, reporter: bench.reporter,
            clock: { owner?.clock ?? 0 }, wait: { try await Task.sleep(for: .milliseconds($0 / (owner?.speed ?? 50))) })
        remote = RemotePlayer(
            devices: devices, arriving: arriving, mover: mover, player: bench.player, library: bench.library,
            clock: { owner?.clock ?? 0 }, wait: { try await Task.sleep(for: .milliseconds($0 / (owner?.speed ?? 50))) })
        owner = self
        devices.screenChanged(isOnScreen: true)
        try await bench.eventually { core.journal.all.contains("link 30") }
        hear([.fake("kitchen")])
        try await bench.eventually { devices.reach == .connected }
    }

    func hear(_ others: [FfiConnectDevice], own: FfiPlaybackSnapshot? = nil, active: String? = nil) {
        var me = FfiConnectDevice.fake("me", name: "iPhone", music: own)
        me.isActive = active == "me"
        core.hear([me] + others, active: active)
    }

    func count(_ line: String) -> Int { core.journal.all.filter { $0 == line }.count }
    func quiet() async throws { try await Task.sleep(for: .milliseconds(80)) }
    func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        try await bench.eventually(line, condition)
    }
}
