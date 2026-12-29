import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// The app's parts around the player, with a fake core and engine.
@MainActor
final class PlayerBench {
    let core = FakeCore()
    let engine = FakeEngine()
    let store: SessionStore
    let session: SessionService
    let sync: SyncService
    let connection = Connection()
    let library: LibraryStore
    let player: PlayerService
    let reporter: PlayReporter
    let keeper: QueueKeeper
    let recorder: ListenRecorder
    /// Seconds since the test began.
    var time = 1000.0
    let songs: [FfiTrack]
    let defaults: UserDefaults
    private let folder = URL.temporaryDirectory.appending(path: "PlayerBench-\(UUID().uuidString)")

    init(songs: [FfiTrack] = ["a", "b", "c", "d", "e"].map { .fake($0) }) async throws {
        self.songs = songs
        core.answers.songs = songs
        store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        defaults = try #require(UserDefaults(suiteName: folder.lastPathComponent))
        _ = try store.load()
        let server = try #require(URL(string: "https://example.com"))
        let account = Account(server: server, userID: "u1", username: "alice")
        try store.save(SavedSession(account: account, token: "old", renewedAt: .now, isLeaving: false))
        let session = SessionService(
            store: store, cores: FakeCores(core),
            client: { _ in SignInClient(server: server, configuration: StubServer.configuration) },
            stepLimit: .milliseconds(100))
        self.session = session
        sync = SyncService(session: session, delay: .milliseconds(10))
        let library = LibraryStore { session.core }
        self.library = library
        player = PlayerService(session: session, sync: sync, library: library, connection: connection, engine: engine)
        reporter = PlayReporter(player: player) { session.core }
        keeper = QueueKeeper(player: player, reporter: reporter, library: library, defaults: defaults) { session.core }
        weak var owner: PlayerBench?
        recorder = ListenRecorder(
            player: player, library: library, now: { Date(timeIntervalSince1970: owner?.time ?? 0) }
        ) { session.core }
        owner = self
        await session.start()
    }

    isolated deinit {
        try? store.clear()
        defaults.removePersistentDomain(forName: folder.lastPathComponent)
        try? FileManager.default.removeItem(at: folder)
    }

    func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(core.journal.all) \(player.state)", sourceLocation: line)
    }
}
