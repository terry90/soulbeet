import Foundation
import Observation
import SoulbeetCore

/// What signing out or switching accounts would delete for good.
struct Loss: Equatable {
    var unsentChanges: Int
    var downloads: Int
    var isNothing: Bool { unsentChanges == 0 && downloads == 0 }
}

/// The account on this phone and its open library.
@MainActor
@Observable
final class SessionService {
    enum State: Equatable {
        /// Opening the library, or signing out.
        case opening
        case signedOut
        case signedIn(Account)
        /// The server wants a new sign-in. The library stays.
        case ended(Account)
        /// Nothing was deleted. `start()` tries again.
        case failed(String)
    }

    private(set) var state = State.opening
    private(set) var core: (any SessionCore)?
    /// Whether the core has the account's details and its Navidrome address. It keeps them only in memory.
    private(set) var isConnected = false
    /// Grows with every new session of the same account. An answer to an older one says nothing about it.
    private(set) var renewals = 0
    private var isChangingPassword = false
    /// Whether the server has the covers of its catalog. Nil until it was asked.
    private(set) var servesCovers: Bool?
    /// Whether the server looks for previews of songs that are not in the library.
    private(set) var offersClips = false

    /// Runs before the library closes for good, for example to stop the music.
    @ObservationIgnored var beforeClosing: (@MainActor () async -> Void)?

    private var saved: SavedSession?
    private var isBusy = false
    private let store: SessionStore
    private let cores: any CoreOpening
    private let now: () -> Date
    private let client: (URL) -> SignInClient
    private let stepLimit: Duration

    init(
        store: SessionStore = SessionStore(), cores: any CoreOpening = CoreStore(), now: @escaping () -> Date = { .now },
        client: @escaping (URL) -> SignInClient = { SignInClient(server: $0) }, stepLimit: Duration = .seconds(5)
    ) {
        self.store = store
        self.cores = cores
        self.now = now
        self.client = client
        self.stepLimit = stepLimit
    }

    /// Opens the saved account, also without a connection.
    func start() async {
        guard core == nil, !isBusy else { return }
        isBusy = true
        defer { isBusy = false }
        state = .opening
        do {
            saved = try store.load()
            guard let saved else { return state = .signedOut }
            if saved.isLeaving { return try forget() }
            core = try await cores.open(saved)
            state = .signedIn(saved.account)
        } catch {
            state = .failed(plainText(error))
        }
    }

    /// Takes over a new sign-in. For another account, this deletes the library on the phone first.
    func finish(_ signedIn: SignedIn) async throws {
        let new = SavedSession(account: signedIn.account, token: signedIn.token, renewedAt: now(), isLeaving: false)
        if let core, hasLibrary(of: new.account) {
            try await use(new, in: core)
            // The library is already here, so a lost connection can wait for the next sync.
            try? await connect()
            state = .signedIn(new.account)
            return
        }
        if saved != nil { try await signOut() }
        // A sign-in that was cut off can have left files without a saved session.
        try cores.deleteEverything()
        let opened = try await cores.open(new)
        core = opened
        do {
            try await connect()
            try store.save(new)
        } catch {
            core = nil
            isConnected = false
            servesCovers = nil
            offersClips = false
            try? await opened.shutdown()
            try? cores.deleteEverything()
            throw error
        }
        saved = new
        state = .signedIn(new.account)
    }

    /// Whether the open library belongs to this account, so signing in keeps it.
    func hasLibrary(of account: Account) -> Bool {
        core != nil && saved?.account.server == account.server && saved?.account.userID == account.userID
    }

    /// Fetches what the core needs from the server and does not keep.
    func connect() async throws {
        guard let core else { return }
        let known = try await core.fetchBootstrap()
        guard let music = known?.navidrome else { throw SignInError.noMusicServer }
        servesCovers = known?.catalogCovers
        offersClips = known?.clips == true
        try await core.setNavidromeCredentials(creds: music)
        isConnected = true
    }

    /// Reads from the server what the core does not offer.
    func get(_ path: String, query: [URLQueryItem], patience: TimeInterval = 30) async throws -> Data {
        try await ask { try await $0.get(path, query: query, token: $1, patience: patience) }
    }

    /// Asks the server to do what the core does not offer.
    func post(_ path: String, body: Data, patience: TimeInterval = 30) async throws -> Data {
        try await ask { try await $0.post(path, body: body, token: $1, patience: patience) }
    }

    private func ask(_ request: (SignInClient, String) async throws -> Data) async throws -> Data {
        guard case .signedIn = state, let saved else { throw SignInError.sessionEnded }
        do {
            return try await request(client(saved.account.server), saved.token)
        } catch SignInError.sessionEnded {
            // A renewed session or another account may have come first.
            if self.saved == saved { sessionEnded() }
            throw SignInError.sessionEnded
        }
    }

    /// Asks for a new session at most once a day.
    func renewIfDue() async {
        guard case .signedIn = state, !isBusy, let core, let saved else { return }
        let age = now().timeIntervalSince(saved.renewedAt)
        // Below zero, the phone's clock was set back.
        guard age >= 86_400 || age < 0 else { return }
        isBusy = true
        defer { isBusy = false }
        do {
            let token = try await client(saved.account.server).renew(token: saved.token)
            // Signing out or in may have come first.
            guard self.saved == saved else { return }
            var renewed = saved
            renewed.token = token
            renewed.renewedAt = now()
            try await use(renewed, in: core)
        } catch SignInError.sessionEnded {
            if self.saved == saved { sessionEnded() }
        } catch {
            // The old session still works, so the next time is soon enough.
        }
    }

    /// The server ends every session of the account and gives this iPhone a new one.
    func changePassword(from current: String, to new: String) async throws {
        // A renewal in this moment would bring a session that ends right away.
        while isBusy { try await Task.sleep(for: .milliseconds(50)) }
        guard case .signedIn = state, let core, let saved else { throw SignInError.sessionEnded }
        (isBusy, isChangingPassword) = (true, true)
        defer { (isBusy, isChangingPassword) = (false, false) }
        do {
            guard let token = try await core.changePassword(currentPassword: current, newPassword: new), self.saved == saved else { return }
            var renewed = saved
            renewed.token = token
            renewed.renewedAt = now()
            self.saved = renewed
            renewals += 1
            // The account's details can hold the old password.
            isConnected = false
            // The password is new either way. Without this, only the next start asks for it.
            try? store.save(renewed)
        } catch FfiError.ServerHttp(status: 401, _) {
            isChangingPassword = false
            if self.saved == saved { sessionEnded() }
            throw SignInError.sessionEnded
        }
    }

    func sessionEnded() {
        // The server ends the old session before its answer brings the new one.
        guard !isChangingPassword else { return }
        if case .signedIn(let account) = state { state = .ended(account) }
    }

    /// Nil when it cannot be counted.
    func whatWouldBeLost() async -> Loss? {
        guard let core else { return nil }
        await within(stepLimit) { try await core.drainOutboxLast() }
        guard let unsent = try? await core.outboxSummary(), let songs = try? await core.listOfflineTracks() else {
            return nil
        }
        return Loss(unsentChanges: Int(unsent.pendingCount + unsent.deadLetterCount), downloads: songs.count)
    }

    /// Ends the session and deletes the library. Works without a connection.
    func signOut() async throws {
        guard var leaving = saved else { return }
        leaving.isLeaving = true
        try store.save(leaving)
        saved = leaving
        state = .opening
        await beforeClosing?()
        if let core {
            self.core = nil
            isConnected = false
            servesCovers = nil
            offersClips = false
            await within(stepLimit) { try await core.drainOutboxLast() }
            let client = client(leaving.account.server)
            let token = leaving.token
            await within(stepLimit) { try await client.signOut(token: token) }
            await within(stepLimit) { try await core.shutdown() }
        }
        do {
            try forget()
        } catch {
            state = .failed(plainText(error))
            throw error
        }
    }

    /// For a library that cannot be opened. Deletes everything on this phone; the server is not told.
    func startOver() throws {
        guard case .failed = state, !isBusy else { return }
        do {
            try forget()
        } catch {
            state = .failed(plainText(error))
            throw error
        }
    }

    private func use(_ session: SavedSession, in core: any SessionCore) async throws {
        try store.save(session)
        saved = session
        renewals += 1
        // The core drops the account's details with the old session.
        isConnected = false
        try await core.setSoulbeetAuth(auth: .sessionCookie(token: session.token))
    }

    /// The saved session goes last. Until then, the next start does this again.
    private func forget() throws {
        try cores.deleteEverything()
        try store.clear()
        saved = nil
        state = .signedOut
    }
}

/// Runs work and stops waiting for it after the limit. The core does not notice a cancelled task,
/// so a task group would wait for it anyway.
func within(_ limit: Duration, _ work: @escaping @Sendable () async throws -> Void) async {
    let (ended, end) = AsyncStream<Void>.makeStream()
    let job = Task {
        try? await work()
        end.finish()
    }
    let timer = Task {
        try? await Task.sleep(for: limit)
        end.finish()
    }
    for await _ in ended {}
    job.cancel()
    timer.cancel()
}
