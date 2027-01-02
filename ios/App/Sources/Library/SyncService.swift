import Foundation
import Observation
import SoulbeetCore

/// Decides when the library syncs, and keeps the live connection to the server.
@MainActor
@Observable
final class SyncService {
    enum Status: Equatable {
        case idle, syncing, offline
        case failed(String)
    }

    private(set) var status = Status.idle
    /// The last sync did not reach the server.
    private(set) var isServerAway = false
    /// Since the app started.
    private(set) var lastSync: Date?
    /// Music keeps the live connection while the app is not on screen.
    var isPlaying = false { didSet { updateConnection() } }
    /// After a sync, when the changes that waited were sent.
    @ObservationIgnored var onSent: () async -> Void = {}
    @ObservationIgnored var beforeSync: () -> Void = {}

    /// What the server downloads has changed.
    @ObservationIgnored var onTransfers: (FfiTransferSnapshot) -> Void = { _ in }

    /// News of a song or an album somebody asked for.
    @ObservationIgnored var onSongNews: (FfiAcquireAndPlayEvent) -> Void = { _ in }
    @ObservationIgnored var onAlbumNews: (FfiAutoDownloadEvent) -> Void = { _ in }

    /// Notifications came, or were read on another device.
    @ObservationIgnored var onInboxChanged: () -> Void = {}

    private var isOnScreen = false
    /// Back on screen or signed in: renew, sync and connect.
    private var needsRefresh = false
    private var revisions = Revisions()
    private weak var followed: (any SessionCore)?
    private weak var connected: (any SessionCore)?

    private var waiting: Task<Void, Never>?
    private var running: Task<Void, Never>?
    private var syncAgain = false
    private var connecting: Task<Void, Never>?
    private var regular: Task<Void, Never>?

    private let session: SessionService
    private let connection: Connection
    private let delay: Duration
    private let interval: Duration

    init(
        session: SessionService, connection: Connection = Connection(), delay: Duration = .milliseconds(350),
        interval: Duration = .seconds(300)
    ) {
        self.session = session
        self.connection = connection
        self.delay = delay
        self.interval = interval
    }

    // MARK: Syncing

    /// Returns after the sync. During another one, returns after one more that covers this call.
    func syncNow() async {
        if let running {
            syncAgain = true
            return await running.value
        }
        let task = Task {
            repeat {
                syncAgain = false
                await syncOnce()
            } while syncAgain
            running = nil
            planRegularSync()
        }
        running = task
        await task.value
    }

    /// Changes often come in groups, so this waits for a short pause.
    func syncSoon() {
        waiting?.cancel()
        waiting = Task {
            do { try await Task.sleep(for: delay) } catch { return }
            // From here on, a new change must not cancel this one.
            waiting = nil
            await syncNow()
        }
    }

    private func syncOnce() async {
        follow()
        guard let core = session.core, case .signedIn = session.state else { return }
        guard !connection.settings.isOfflineOnly else { return status = .offline }
        status = .syncing
        let result: Status
        let renewals = session.renewals
        do {
            if !session.isConnected { try await connect() }
            beforeSync()
            do {
                _ = try await core.syncNow(forceFull: false)
            } catch where isRefusal(error) {
                // Soulbeet or Navidrome. The account's details tell which, and bring new ones for Navidrome.
                try await connect()
                _ = try await core.syncNow(forceFull: false)
            }
            result = .idle
        } catch SignInError.sessionEnded where session.renewals != renewals {
            syncAgain = true
            return status = .idle
        } catch {
            result = outcome(of: error)
        }
        // Signing out may have come first.
        guard session.core === core else { return }
        guard !connection.settings.isOfflineOnly else { return status = .offline }
        status = result
        isServerAway = result == .offline
        guard result == .idle, case .signedIn = session.state else { return }
        lastSync = .now
        _ = try? await core.drainOutbox()
        _ = try? await core.drainDiscoveryPlays()
        await onSent()
    }

    /// Navidrome's own website tells Soulbeet nothing about its changes, so the app looks now and then.
    private func planRegularSync() {
        regular?.cancel()
        regular = nil
        guard isOnScreen, connection.isOnline, case .signedIn = session.state else { return }
        regular = Task { [weak self, interval] in
            do { try await Task.sleep(for: interval) } catch { return }
            guard let self, connection.isOnline else { return }
            // From here on, planning the next one must not cancel this one.
            regular = nil
            await syncNow()
        }
    }

    // MARK: Offline only

    /// While it is on, nothing leaves the phone. Turning it off sends what waited.
    func setOfflineOnly(_ on: Bool) {
        connection.settings.isOfflineOnly = on
        session.core?.setOfflineOnly(offlineOnly: on)
        if !on { needsRefresh = true }
        updateConnection()
    }

    private func connect() async throws {
        do {
            try await session.connect()
        } catch FfiError.ServerHttp(status: 401, _) {
            throw SignInError.sessionEnded
        }
    }

    private func isRefusal(_ error: any Error) -> Bool {
        switch error {
        case FfiError.ServerHttp(status: 401, _), FfiError.Subsonic(code: 40, _): true
        default: false
        }
    }

    private func outcome(of error: any Error) -> Status {
        switch error {
        case FfiError.Http, FfiError.Offline:
            return .offline
        case SignInError.sessionEnded:
            session.sessionEnded()
            return .idle
        default:
            return .failed(plainText(error))
        }
    }

    // MARK: Live updates

    func screenChanged(isOnScreen: Bool) {
        if isOnScreen, !self.isOnScreen { needsRefresh = true }
        self.isOnScreen = isOnScreen
        updateConnection()
    }

    /// Call after signing in or out, and when a session ends.
    func sessionChanged() {
        follow()
        if case .signedIn = session.state, isOnScreen { needsRefresh = true }
        updateConnection()
    }

    /// Nothing of one account counts for the next one.
    private func follow() {
        guard followed !== session.core else { return }
        followed = session.core
        revisions = Revisions()
        lastSync = nil
        status = .idle
        isServerAway = false
    }

    private var wanted: (any SessionCore)? {
        guard isOnScreen || isPlaying, !connection.settings.isOfflineOnly, case .signedIn = session.state else {
            return nil
        }
        return session.core
    }

    /// One step after the other, and every step looks at what is wanted by then. So the last change wins.
    private func updateConnection() {
        if connection.settings.isOfflineOnly, case .signedIn = session.state { status = .offline }
        planRegularSync()
        let previous = connecting
        connecting = Task {
            await previous?.value
            await connectOrDisconnect()
        }
    }

    private func connectOrDisconnect() async {
        if let connected, connected !== wanted {
            self.connected = nil
            try? await connected.disconnectTransfersWs()
        }
        if wanted != nil, needsRefresh {
            needsRefresh = false
            // A new session in the middle of a sync would make it fail.
            await running?.value
            await session.renewIfDue()
            await syncNow()
        }
        guard let core = wanted, core !== connected else { return }
        core.setTransferListener(listener: LiveUpdateListener { [weak self, weak core] in self?.received($0, from: core) })
        // From here on, the core connects again by itself, also when this first attempt fails.
        connected = core
        try? await core.connectTransfersWs()
    }

    private func received(_ update: LiveUpdate, from core: (any SessionCore)?) {
        guard core != nil, core === session.core else { return }
        follow()
        switch update {
        case .connected(let epoch, let numbers):
            if revisions.inboxConnected(epoch: epoch, numbers.notifications) { onInboxChanged() }
            let hasChanges = revisions.connected(epoch: epoch, numbers)
            // A connection after a sync that failed is the sign that the server is back.
            if hasChanges || (status != .idle && status != .syncing) { syncSoon() }
        case .changed(let area, let number):
            if revisions.changed(area: area, number: number) { syncSoon() }
        case .notified(let number):
            if revisions.inboxChanged(number: number) { onInboxChanged() }
        case .missed:
            onInboxChanged()
            syncSoon()
        case .transfers(let snapshot):
            onTransfers(snapshot)
        case .song(let event): onSongNews(event)
        case .album(let event): onAlbumNews(event)
        }
    }
}

private enum LiveUpdate: Sendable {
    case connected(epoch: String, FfiDomainRevisions)
    case changed(area: String, number: UInt64)
    case notified(UInt64)
    case missed
    case transfers(FfiTransferSnapshot)
    case song(FfiAcquireAndPlayEvent)
    case album(FfiAutoDownloadEvent)
}

/// The core calls this on its own threads. Updates reach the main actor in the order they came.
private final class LiveUpdateListener: TransferEventListener {
    private let deliver: @MainActor @Sendable (LiveUpdate) -> Void

    init(deliver: @escaping @MainActor @Sendable (LiveUpdate) -> Void) { self.deliver = deliver }

    func onRevisionsSync(serverEpoch: String, revisions: FfiDomainRevisions) {
        send(.connected(epoch: serverEpoch, revisions))
    }

    func onDomainChanged(domain: String, rev: UInt64, curationPatch: FfiCurationPatch?, resourceId: String?) {
        send(domain == "notifications" ? .notified(rev) : .changed(area: domain, number: rev))
    }

    func onEventsLagged(skipped: UInt64) { send(.missed) }

    func onTransfersChanged(snapshot: FfiTransferSnapshot) { send(.transfers(snapshot)) }
    func onTransferImported(item: String, title: String, batchId: String?) {}
    func onAcquireAndPlay(event: FfiAcquireAndPlayEvent) { send(.song(event)) }
    func onAutoDownload(event: FfiAutoDownloadEvent) { send(.album(event)) }
    func onNotificationReceived(notification: FfiUserNotification, rev: UInt64) { send(.notified(rev)) }

    private func send(_ update: LiveUpdate) {
        DispatchQueue.main.async { [deliver] in deliver(update) }
    }
}
