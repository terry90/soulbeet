import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class SyncServiceTests {
    private let journal = Journal()
    private let core: FakeCore
    private let store: SessionStore
    private let folder = URL.temporaryDirectory.appending(path: "SyncServiceTests-\(UUID().uuidString)")
    private let server = StubServer(.init(headers: ["Set-Cookie": "auth_token=renewed"], body: "null"))
    private let session: SessionService
    private let sync: SyncService
    private let connection = Connection()

    init() throws {
        core = FakeCore(journal)
        store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        session = SessionService(
            store: store, cores: FakeCores(core),
            client: { SignInClient(server: $0, configuration: StubServer.configuration) },
            stepLimit: .milliseconds(200))
        sync = SyncService(session: session, connection: connection, delay: .milliseconds(50))
        _ = try store.load()
        try save(renewedAt: .now)
    }

    isolated deinit {
        try? store.clear()
        try? FileManager.default.removeItem(at: folder)
    }

    private func save(renewedAt: Date) throws {
        let account = Account(server: server.url, userID: "u1", username: "alice")
        try store.save(SavedSession(account: account, token: "old", renewedAt: renewedAt, isLeaving: false))
    }

    private func count(_ line: String) -> Int { journal.all.filter { $0 == line }.count }

    private func eventually(_ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(journal.all) \(sync.status)")
    }

    /// Long enough for anything that should not happen.
    private func quiet() async throws { try await Task.sleep(for: .milliseconds(250)) }

    private let numbers = FfiDomainRevisions(
        library: 1, playlists: 1, curation: 1, mixes: 1, discovery: 1, settings: 1, notifications: 1)

    // MARK: Syncing

    @Test func syncsAndThenSendsWhatWaits() async throws {
        await session.start()
        #expect(sync.lastSync == nil)
        await sync.syncNow()
        #expect(sync.status == .idle && sync.lastSync != nil)
        #expect(journal.all == ["open alice old", "bootstrap", "navidrome", "sync", "drain waiting", "drain discovery"])
        await sync.syncNow()
        #expect(count("bootstrap") == 1 && count("sync") == 2)
    }

    /// Otherwise everything would look online for a moment with every new try.
    @Test func theServerStaysAwayUntilASyncWorks() async throws {
        await session.start()
        core.answers.syncs = [.failure(.Http(detail: ""))]
        await sync.syncNow()
        #expect(sync.isServerAway)
        core.answers.holdsSync = true
        let second = Task { await sync.syncNow() }
        try await eventually { sync.status == .syncing }
        #expect(sync.isServerAway)
        core.answers.holdsSync = false
        await second.value
        #expect(!sync.isServerAway)
    }

    @Test func doesNothingSignedOut() async throws {
        try store.clear()
        await session.start()
        await sync.syncNow()
        #expect(sync.status == .idle && journal.all.isEmpty)
    }

    @Test func manyChangesCauseOneSync() async throws {
        await session.start()
        for _ in 0..<20 { sync.syncSoon() }
        try await eventually { count("sync") == 1 }
        try await quiet()
        #expect(count("sync") == 1)
    }

    @Test func changesDuringASyncCauseOneMore() async throws {
        await session.start()
        core.answers.holdsSync = true
        let first = Task { await sync.syncNow() }
        try await eventually { count("sync") == 1 }
        #expect(sync.status == .syncing)
        for _ in 0..<5 {
            sync.syncSoon()
            try await Task.sleep(for: .milliseconds(70))
        }
        #expect(count("sync") == 1)
        core.answers.holdsSync = false
        await first.value
        try await quiet()
        #expect(count("sync") == 2 && sync.status == .idle)
    }

    // MARK: Problems

    /// Without a restart, the next try has to work.
    @Test func recoversFromAStartWithoutAConnection() async throws {
        core.answers.bootstrap = .failure(.Http(detail: ""))
        await session.start()
        await sync.syncNow()
        #expect(sync.status == .offline && count("sync") == 0)
        core.answers.bootstrap = .success(.with(navidrome: .fake))
        await sync.syncNow()
        #expect(sync.status == .idle && journal.all.suffix(5) == ["bootstrap", "navidrome", "sync", "drain waiting", "drain discovery"])
    }

    @Test(arguments: [
        (FfiError.Http(detail: ""), SyncService.Status.offline),
        (.Offline(detail: ""), .offline),
        (.ServerHttp(status: 500, body: ""), .failed("The server answered with error 500.")),
    ])
    func saysWhyASyncFailed(error: FfiError, status: SyncService.Status) async throws {
        await session.start()
        core.answers.syncs = [.failure(error)]
        await sync.syncNow()
        #expect(sync.status == status && sync.lastSync == nil && count("drain waiting") == 0)
        #expect(session.state == .signedIn(Account(server: server.url, userID: "u1", username: "alice")))
    }

    @Test func endsTheSessionWhenTheServerRefusesIt() async throws {
        await session.start()
        core.answers.bootstrap = .failure(.ServerHttp(status: 401, body: ""))
        await sync.syncNow()
        #expect(session.state == .ended(Account(server: server.url, userID: "u1", username: "alice")))
        #expect(sync.status == .idle)
    }

    /// Navidrome refuses a changed password in its own way. The Soulbeet session is still good.
    @Test(arguments: [FfiError.ServerHttp(status: 401, body: ""), .Subsonic(code: 40, detail: "")])
    func asksForNewMusicDetailsBeforeGivingUp(error: FfiError) async throws {
        await session.start()
        core.answers.syncs = [.failure(error)]
        await sync.syncNow()
        #expect(sync.status == .idle && count("bootstrap") == 2 && count("sync") == 2)

        core.answers.syncs = [.failure(error), .failure(error)]
        await sync.syncNow()
        guard case .failed = sync.status else { return #expect(Bool(false), "\(sync.status)") }
        #expect(session.state == .signedIn(Account(server: server.url, userID: "u1", username: "alice")))
    }

    // MARK: Live updates

    @Test func syncsThenConnectsOnScreen() async throws {
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { count("connect") == 1 }
        #expect(journal.all.suffix(4) == ["sync", "drain waiting", "drain discovery", "connect"])
        sync.screenChanged(isOnScreen: false)
        try await eventually { journal.all.last == "disconnect" }
    }

    @Test func renewsBeforeItSyncs() async throws {
        try save(renewedAt: .now - 100_000)
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { count("connect") == 1 }
        let steps = journal.all
        #expect(try #require(steps.firstIndex(of: "auth renewed")) < #require(steps.firstIndex(of: "sync")))
    }

    @Test func staysConnectedWhilePlaying() async throws {
        await session.start()
        sync.screenChanged(isOnScreen: true)
        sync.isPlaying = true
        sync.screenChanged(isOnScreen: false)
        try await eventually { count("connect") == 1 }
        try await quiet()
        #expect(count("disconnect") == 0)
        sync.isPlaying = false
        try await eventually { count("disconnect") == 1 }
    }

    @Test(arguments: [true, false])
    func theLastOfQuickSwitchesWins(last: Bool) async throws {
        await session.start()
        for step in 0..<9 { sync.screenChanged(isOnScreen: step.isMultiple(of: 2)) }
        sync.screenChanged(isOnScreen: last)
        try await quiet()
        try await quiet()
        #expect(count("connect") - count("disconnect") == (last ? 1 : 0), "\(journal.all)")
    }

    /// The answer to the old session arrives after the new one.
    @Test func aNewPasswordDuringASyncKeepsTheSession() async throws {
        await session.start()
        core.answers.bootstrap = .failure(.ServerHttp(status: 401, body: ""))
        core.answers.onTheWay = { [core, session] in
            core.answers.onTheWay = nil
            core.answers.bootstrap = .success(.with(navidrome: .fake))
            try? await session.changePassword(from: "a", to: "b")
        }
        await sync.syncNow()
        #expect(session.state == .signedIn(Account(server: server.url, userID: "u1", username: "alice")))
        #expect(sync.status == .idle && sync.lastSync != nil)
    }

    @Test func connectsAfterSigningInOnScreen() async throws {
        sync.screenChanged(isOnScreen: true)
        try await quiet()
        #expect(count("connect") == 0)
        await session.start()
        sync.sessionChanged()
        try await eventually { count("connect") == 1 }
        #expect(count("sync") == 1)
        session.sessionEnded()
        sync.sessionChanged()
        try await eventually { count("disconnect") == 1 }
    }

    @Test func aNotificationDoesNotSyncTheLibrary() async throws {
        var news = 0
        sync.onInboxChanged = { news += 1 }
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { core.listener != nil && count("sync") == 1 }
        let listener = try #require(core.listener)
        listener.onNotificationReceived(notification: .share("a"), rev: 3)
        listener.onDomainChanged(domain: "notifications", rev: 3, curationPatch: nil, resourceId: nil)
        try await eventually { news == 1 }
        listener.onDomainChanged(domain: "notifications", rev: 4, curationPatch: nil, resourceId: nil)
        try await eventually { news == 2 }
        try await quiet()
        #expect(news == 2 && count("sync") == 1)
    }

    @Test func passesTransfersOnWithoutASync() async throws {
        var lists: [UInt32] = []
        sync.onTransfers = { lists.append($0.activeCount) }
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { core.listener != nil && count("sync") == 1 }
        let listener = try #require(core.listener)
        listener.onTransfersChanged(snapshot: .fake(active: 1))
        listener.onTransfersChanged(snapshot: .fake(active: 2))
        try await eventually { lists == [1, 2] }
        try await quiet()
        #expect(count("sync") == 1)
    }

    @Test func followsAnnouncements() async throws {
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { core.listener != nil && count("connect") == 1 }
        let listener = try #require(core.listener)
        listener.onRevisionsSync(serverEpoch: "a", revisions: numbers)
        try await eventually { count("sync") == 2 }
        listener.onRevisionsSync(serverEpoch: "a", revisions: numbers)
        listener.onDomainChanged(domain: "curation", rev: 1, curationPatch: nil, resourceId: nil)
        listener.onDomainChanged(domain: "notifications", rev: 9, curationPatch: nil, resourceId: nil)
        try await quiet()
        #expect(count("sync") == 2)
        listener.onDomainChanged(domain: "curation", rev: 2, curationPatch: nil, resourceId: nil)
        try await eventually { count("sync") == 3 }
        listener.onEventsLagged(skipped: 4)
        try await eventually { count("sync") == 4 }
    }

    /// The core connects again by itself. That is the sign that the server is back.
    @Test func syncsWhenTheConnectionComesBack() async throws {
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { core.listener != nil && count("connect") == 1 }
        let listener = try #require(core.listener)
        listener.onRevisionsSync(serverEpoch: "a", revisions: numbers)
        try await eventually { count("sync") == 2 }
        core.answers.syncs = [.failure(.Http(detail: ""))]
        await sync.syncNow()
        #expect(sync.status == .offline)
        listener.onRevisionsSync(serverEpoch: "a", revisions: numbers)
        try await eventually { count("sync") == 4 && sync.status == .idle }
    }

    @Test func keepsListeningAfterAFailedFirstConnection() async throws {
        core.answers.connectFails = true
        core.answers.bootstrap = .failure(.Http(detail: ""))
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { count("connect") == 1 }
        #expect(sync.status == .offline)
        core.answers.bootstrap = .success(.with(navidrome: .fake))
        core.listener?.onRevisionsSync(serverEpoch: "a", revisions: numbers)
        try await eventually { count("sync") == 1 && sync.status == .idle }
        sync.screenChanged(isOnScreen: false)
        try await eventually { count("disconnect") == 1 }
    }

    // MARK: Offline only

    @Test func offlineOnlyClosesTheConnection() async throws {
        try save(renewedAt: .now - 100_000)
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { count("connect") == 1 }
        sync.setOfflineOnly(true)
        try await eventually { count("disconnect") == 1 }
        #expect(connection.settings.isOfflineOnly && !connection.isOnline && count("offline only true") == 1)
        let before = journal.all
        await sync.syncNow()
        sync.syncSoon()
        sync.screenChanged(isOnScreen: false)
        sync.screenChanged(isOnScreen: true)
        try await quiet()
        #expect(journal.all == before && sync.status == .offline)
    }

    @Test func offlineOnlyHoldsAfterARestart() async throws {
        try save(renewedAt: .now - 100_000)
        connection.settings.isOfflineOnly = true
        await session.start()
        sync.sessionChanged()
        sync.screenChanged(isOnScreen: true)
        try await quiet()
        #expect(journal.all == ["open alice old"] && sync.status == .offline)
    }

    @Test func turningOfflineOnlyOffSendsWhatWaited() async throws {
        connection.settings.isOfflineOnly = true
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await quiet()
        sync.setOfflineOnly(false)
        try await eventually { count("connect") == 1 }
        #expect(
            journal.all == [
                "open alice old", "offline only false", "bootstrap", "navidrome", "sync", "drain waiting",
                "drain discovery", "connect",
            ])
    }

    // MARK: Every few minutes

    /// Navidrome's own website tells Soulbeet nothing, so the app has to look.
    @Test func syncsEveryFewMinutesOnScreen() async throws {
        let sync = SyncService(session: session, connection: connection, interval: .milliseconds(60))
        await session.start()
        sync.screenChanged(isOnScreen: true)
        try await eventually { count("sync") >= 3 }
        sync.screenChanged(isOnScreen: false)
        try await quiet()
        let atRest = count("sync")
        try await quiet()
        #expect(count("sync") == atRest)

        connection.update(isOnline: false, isLimited: false)
        sync.screenChanged(isOnScreen: true)
        try await quiet()
        let offline = count("sync")
        try await quiet()
        #expect(count("sync") == offline)
        // Coming back online syncs, and the clock runs again.
        connection.update(isOnline: true, isLimited: false)
        sync.syncSoon()
        try await eventually { count("sync") >= offline + 3 }
        session.sessionEnded()
        sync.sessionChanged()
        try await quiet()
        let ended = count("sync")
        try await quiet()
        #expect(count("sync") == ended)
    }

    @Test func forgetsTheLastSyncAfterSigningOut() async throws {
        await session.start()
        await sync.syncNow()
        #expect(sync.lastSync != nil)
        try await session.signOut()
        sync.sessionChanged()
        #expect(sync.lastSync == nil && sync.status == .idle)
    }
}
