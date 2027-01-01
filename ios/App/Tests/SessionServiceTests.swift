import Foundation
import SoulbeetCore
import Synchronization
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class SessionServiceTests {
    private let journal = Journal()
    private let core: FakeCore
    private let cores: FakeCores
    private let store: SessionStore
    private let folder = URL.temporaryDirectory.appending(path: "SessionServiceTests-\(UUID().uuidString)")
    private let server: StubServer
    private let reply = ReplyBox()
    private var now = Date(timeIntervalSince1970: 1_000_000)
    private var service: SessionService!

    init() {
        core = FakeCore(journal)
        cores = FakeCores(core)
        store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        weak var owner: SessionServiceTests?
        let journal = journal
        let reply = reply
        server = StubServer { request in
            journal.add("server \(request.url.lastPathComponent)")
            return reply.value.withLock { $0 }
        }
        owner = self
        service = SessionService(
            store: store, cores: cores, now: { owner?.now ?? .distantPast },
            client: { SignInClient(server: $0, configuration: StubServer.configuration) },
            stepLimit: .milliseconds(200))
    }

    isolated deinit {
        try? store.clear()
        try? FileManager.default.removeItem(at: folder)
    }

    private final class ReplyBox: Sendable {
        let value = Mutex(StubServer.Reply(headers: ["Set-Cookie": "auth_token=renewed"], body: "null"))
    }

    private func account(_ name: String = "alice") -> Account {
        Account(server: server.url, userID: "id-\(name)", username: name)
    }

    private func saveSession(isLeaving: Bool = false) throws {
        _ = try store.load()
        try store.save(SavedSession(account: account(), token: "old", renewedAt: now, isLeaving: isLeaving))
    }

    // MARK: Starting

    @Test func startsSignedOut() async {
        #expect(service.state == .opening)
        await service.start()
        #expect(service.state == .signedOut && service.core == nil && journal.all.isEmpty)
    }

    /// The library has to open without a connection, so starting asks no server.
    @Test func opensTheLibraryWithoutTheServer() async throws {
        core.answers.bootstrap = .failure(.Http(detail: ""))
        try saveSession()
        await service.start()
        #expect(service.state == .signedIn(account()) && service.core === core && !service.isConnected)
        #expect(journal.all == ["open alice old"])
    }

    @Test func offersARetryWhenTheKeychainFails() async throws {
        // A file where the folder of the mark should be.
        try Data().write(to: folder)
        await service.start()
        guard case .failed = service.state else { return #expect(Bool(false), "\(service.state)") }
        #expect(journal.all.isEmpty)
        try FileManager.default.removeItem(at: folder)
        await service.start()
        #expect(service.state == .signedOut)
    }

    @Test func keepsEverythingWhenTheLibraryCannotOpen() async throws {
        try saveSession()
        cores.openError = .Database(detail: "")
        await service.start()
        #expect(service.state == .failed("The database on the phone could not be used."))
        #expect(!journal.all.contains("delete"))
        #expect(try store.load()?.token == "old")
        cores.openError = nil
        await service.start()
        #expect(service.state == .signedIn(account()))
    }

    @Test func finishesAnInterruptedSignOut() async throws {
        try saveSession(isLeaving: true)
        await service.start()
        #expect(service.state == .signedOut && journal.all == ["delete"])
        #expect(try store.load() == nil)
    }

    // MARK: Signing in

    @Test func signsIn() async throws {
        await service.start()
        try await service.finish(SignedIn(account: account(), token: "new"))
        #expect(service.state == .signedIn(account()) && service.core === core && service.isConnected)
        // Files of a sign-in that was cut off must not end up in this library.
        #expect(journal.all == ["delete", "open alice new", "bootstrap", "navidrome"])
        #expect(
            try store.load() == SavedSession(account: account(), token: "new", renewedAt: now, isLeaving: false))
    }

    @Test func knowsWhetherTheServerHasCovers() async throws {
        core.answers.bootstrap = .success(.with(navidrome: .fake, covers: true))
        await service.start()
        #expect(service.servesCovers == nil)
        try await service.finish(SignedIn(account: account(), token: "new"))
        #expect(service.servesCovers == true)
        try await service.signOut()
        #expect(service.servesCovers == nil)
    }

    @Test func offersPreviewsOnlyWhenTheServerDoes() async throws {
        await service.start()
        #expect(!service.offersClips)
        core.answers.bootstrap = .success(.with(navidrome: .fake, clips: true))
        try await service.finish(SignedIn(account: account(), token: "new"))
        #expect(service.offersClips)
        try await service.signOut()
        #expect(!service.offersClips)
    }

    @Test func leavesNothingBehindWhenSigningInFails() async throws {
        await service.start()
        for bootstrap in [FfiClientBootstrap.with(navidrome: nil), nil] {
            core.answers.bootstrap = .success(bootstrap)
            await #expect(throws: SignInError.noMusicServer) {
                try await service.finish(SignedIn(account: account(), token: "new"))
            }
        }
        core.answers.bootstrap = .failure(.ServerHttp(status: 500, body: ""))
        await #expect(throws: FfiError.self) {
            try await service.finish(SignedIn(account: account(), token: "new"))
        }
        #expect(service.state == .signedOut && service.core == nil)
        #expect(journal.all.suffix(2) == ["shutdown", "delete"])
        #expect(try store.load() == nil)
    }

    // MARK: An ended session

    @Test func keepsTheLibraryWhenTheSessionEnds() async throws {
        try saveSession()
        await service.start()
        service.sessionEnded()
        #expect(service.state == .ended(account()) && service.core === core)
        #expect(!journal.all.contains("delete") && !journal.all.contains("shutdown"))
    }

    @Test func signsInAgainWithTheSameLibrary() async throws {
        try saveSession()
        await service.start()
        service.sessionEnded()
        try await service.finish(SignedIn(account: account(), token: "new"))
        #expect(service.state == .signedIn(account()) && service.isConnected)
        #expect(journal.all == ["open alice old", "auth new", "bootstrap", "navidrome"])
        #expect(try store.load()?.token == "new")
    }

    /// The new session is good, so a weak connection right after it must not undo it.
    @Test func signsInAgainDespiteALostConnection() async throws {
        try saveSession()
        await service.start()
        service.sessionEnded()
        core.answers.bootstrap = .failure(.Http(detail: ""))
        try await service.finish(SignedIn(account: account(), token: "new"))
        #expect(service.state == .signedIn(account()) && !service.isConnected)
        #expect(try store.load()?.token == "new")
    }

    @Test func removesTheLibraryBeforeAnotherAccount() async throws {
        try saveSession()
        await service.start()
        service.sessionEnded()
        try await service.finish(SignedIn(account: account("bob"), token: "bobs"))
        #expect(service.state == .signedIn(account("bob")))
        let steps = journal.all
        let opened = try #require(steps.firstIndex(of: "open bob bobs"))
        #expect(try #require(steps.firstIndex(of: "shutdown")) < #require(steps.firstIndex(of: "delete")))
        #expect(steps[..<opened].contains("delete") && !steps[opened...].contains("delete"))
        #expect(try store.load()?.account == account("bob"))
    }

    // MARK: Renewing

    @Test func renewsOnceADay() async throws {
        try saveSession()
        await service.start()
        now += 86_399
        await service.renewIfDue()
        #expect(server.requests.isEmpty)
        now += 1
        await service.renewIfDue()
        await service.renewIfDue()
        #expect(journal.all == ["open alice old", "server refresh", "auth renewed"])
        #expect(!service.isConnected)
        #expect(
            try store.load() == SavedSession(account: account(), token: "renewed", renewedAt: now, isLeaving: false))
    }

    /// Only 401 ends a session. A server that is down must not ask for a password.
    @Test(arguments: [401, 500, 403, 404])
    func endsTheSessionOnlyOn401(status: Int) async throws {
        try saveSession()
        await service.start()
        now += 100_000
        reply.value.withLock { $0 = .init(status: status) }
        await service.renewIfDue()
        #expect(service.state == (status == 401 ? .ended(account()) : .signedIn(account())))
        #expect(try store.load()?.token == "old")
        #expect(!journal.all.contains("delete"))
    }

    // MARK: A new password

    /// The server ends all sessions, so the new one has to be kept.
    @Test func aNewPasswordKeepsThisIPhoneSignedIn() async throws {
        try saveSession()
        await service.start()
        now += 50
        try await service.changePassword(from: "a", to: "b")
        #expect(journal.all == ["open alice old", "password a b"])
        #expect(service.state == .signedIn(account()) && !service.isConnected)
        #expect(try store.load() == SavedSession(account: account(), token: "fresh", renewedAt: now, isLeaving: false))
    }

    /// Another request can hear of the end of the old session first.
    @Test func theOldSessionMayEndMeanwhile() async throws {
        try saveSession()
        await service.start()
        core.answers.onTheWay = { [service] in await service?.sessionEnded() }
        try await service.changePassword(from: "a", to: "b")
        #expect(service.state == .signedIn(account()))
        service.sessionEnded()
        #expect(service.state == .ended(account()))
    }

    @Test(arguments: [401, 409, 500])
    func aRefusedPasswordChangesNothing(status: UInt16) async throws {
        try saveSession()
        await service.start()
        core.answers.password = .failure(.ServerHttp(status: status, body: ""))
        await #expect(throws: (any Error).self) { try await service.changePassword(from: "a", to: "b") }
        #expect(service.state == (status == 401 ? .ended(account()) : .signedIn(account())))
        #expect(try store.load()?.token == "old")
    }

    /// From a server that does not end sessions.
    @Test func keepsTheSessionWithoutANewOne() async throws {
        try saveSession()
        await service.start()
        core.answers.password = .success(nil)
        try await service.changePassword(from: "a", to: "b")
        #expect(try store.load()?.token == "old" && service.state == .signedIn(account()))
    }

    // MARK: Signing out

    @Test func signsOutInOrder() async throws {
        try saveSession()
        await service.start()
        try await service.signOut()
        #expect(service.state == .signedOut && service.core == nil)
        #expect(journal.all == ["open alice old", "drain", "server logout", "shutdown", "delete"])
        #expect(try store.load() == nil)
    }

    @Test func signsOutWithoutTheServer() async throws {
        try saveSession()
        await service.start()
        core.answers.drain = .failure(.Http(detail: ""))
        reply.value.withLock { $0 = .init(status: 500) }
        try await service.signOut()
        #expect(service.state == .signedOut && journal.all.suffix(2) == ["shutdown", "delete"])
    }

    @Test func doesNotWaitForeverToSignOut() async throws {
        try saveSession()
        await service.start()
        core.answers.drainHangs = true
        let start = ContinuousClock.now
        try await service.signOut()
        #expect(ContinuousClock.now - start < .seconds(3))
        #expect(service.state == .signedOut)
    }

    /// The next start has to finish this instead of opening half a library.
    @Test func remembersASignOutThatCouldNotFinish() async throws {
        try saveSession()
        await service.start()
        cores.cannotDelete = true
        await #expect(throws: CocoaError.self) { try await service.signOut() }
        guard case .failed = service.state else { return #expect(Bool(false), "\(service.state)") }
        #expect(try store.load()?.isLeaving == true)
        cores.cannotDelete = false
        await service.start()
        #expect(service.state == .signedOut)
        #expect(try store.load() == nil)
    }

    @Test func countsWhatWouldBeLost() async throws {
        try saveSession()
        await service.start()
        core.answers.downloads = 3
        core.answers.summary = .success(
            FfiOutboxSummary(pendingCount: 2, deadLetterCount: 1, oldestPendingAt: nil, lastError: nil))
        #expect(await service.whatWouldBeLost() == Loss(unsentChanges: 3, downloads: 3))
        #expect(journal.all.last == "drain")
        core.answers.summary = .failure(.Database(detail: ""))
        #expect(await service.whatWouldBeLost() == nil)
    }

    // MARK: Starting over

    @Test func startingOverDeletesWhatCannotBeOpened() async throws {
        try saveSession()
        cores.openError = .Database(detail: "")
        await service.start()
        #expect(!journal.all.contains("delete"))
        try service.startOver()
        #expect(service.state == .signedOut && journal.all.last == "delete")
        #expect(try store.load() == nil)
    }

    @Test func startingOverNeverTouchesAnOpenLibrary() async throws {
        try saveSession()
        await service.start()
        try service.startOver()
        #expect(service.state == .signedIn(account()) && !journal.all.contains("delete"))
    }

    @Test func aFailedStartOverSaysSo() async throws {
        try saveSession()
        cores.openError = .Database(detail: "")
        await service.start()
        cores.cannotDelete = true
        #expect(throws: (any Error).self) { try service.startOver() }
        guard case .failed = service.state else { return #expect(Bool(false), "\(service.state)") }
        #expect(try store.load() != nil)
    }
}
