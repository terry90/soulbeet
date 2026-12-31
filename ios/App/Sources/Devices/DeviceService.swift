import AVFoundation
import Foundation
import Observation
import SoulbeetCore

/// The other devices of this account. Tells them what plays here and does what they ask for.
/// Only one device plays at a time: the server pauses the others.
@MainActor
@Observable
final class DeviceService {
    enum Reach: Equatable {
        case offlineOnly, connecting, connected
        /// In plain words.
        case failed(String)
    }

    enum NameError: Error { case empty }

    private(set) var reach = Reach.connecting
    /// The others with their music, in the order in which this iPhone met them.
    private(set) var devices: [FfiConnectDevice] = []
    private(set) var activeID: String?
    /// Also those that have left.
    private(set) var known: [FfiKnownDevice] = []
    /// As the server tells it, with this iPhone. Nil without a connection.
    @ObservationIgnored private(set) var state: FfiConnectState?
    let ownID: String
    var ownName: String { connection.settings.deviceName }

    enum News {
        /// Something about the devices or the connection has changed.
        case state(FfiConnectState)
        /// Another device tells what it plays.
        case heard(String, FfiPlaybackSnapshot)
    }
    @ObservationIgnored private var observers: [(News) -> Void] = []

    /// The local player may still hold a song while another output takes over.
    @ObservationIgnored private var memberBlocked: @MainActor () -> Bool = { false }
    @ObservationIgnored var loadingMusic = false {
        didSet { if loadingMusic != oldValue { report() } }
    }

    /// Commands that bring songs, and every pause, because it also stops songs that are still on their way.
    @ObservationIgnored var onMusic: (FfiConnectCommand, _ sender: String) -> Void = { _, _ in }
    /// The answer to music that was sent here.
    @ObservationIgnored var receipt: () -> FfiMoveReceipt? = { nil }

    /// True for a pause of another device that must not stop the music here.
    @ObservationIgnored var refusesPause: (_ sender: String) -> Bool = { _ in false }

    /// Members must not start music over it.
    @ObservationIgnored var isPreviewHeard: () -> Bool = { false }

    /// Music on another device is controlled from here, also from the Lock Screen.
    @ObservationIgnored var isControlling = false {
        didSet {
            guard isControlling != oldValue else { return }
            if !isControlling, !isOnScreen { startLingering() }
            update()
        }
    }

    private var isOnScreen = false
    private var needsNewLink = false
    private var hasSentName = false
    private weak var linked: (any SessionCore)?
    private var changing: Task<Void, Never>?
    private var lingering: Task<Void, Never>?
    private var reporting: Task<Void, Never>?
    private var ticking: Task<Void, Never>?
    private var sending: Task<Bool, Never>?

    private let session: SessionService
    private let sync: SyncService
    private let player: PlayerService
    private let reporter: PlayReporter
    private let connection: Connection
    private let reportDelay: Duration
    private let interval: Duration
    private let linger: Duration

    init(
        session: SessionService, sync: SyncService, player: PlayerService, reporter: PlayReporter, connection: Connection,
        ownID: String = CoreStore.deviceID(), reportDelay: Duration = .milliseconds(120), interval: Duration = .seconds(5),
        linger: Duration = .seconds(20)
    ) {
        self.session = session
        self.sync = sync
        self.player = player
        self.reporter = reporter
        self.connection = connection
        self.ownID = ownID
        self.reportDelay = reportDelay
        self.interval = interval
        self.linger = linger
        player.observe { [weak self] in self?.received($0) }
        // Hearts and ratings of the song.
        follow({ [weak self] in self?.player.currentSong }) { [weak self] _ in self?.report() }
        follow({ [weak self] in self?.player.hasEndless }) { [weak self] _ in self?.report() }
        follow({ [weak self] in self?.player.canShareSong }) { [weak self] _ in self?.report() }
        follow({ connection.settings.isOfflineOnly }) { [weak self] _ in self?.update() }
        follow({ connection.isOnline }) { [weak self] isOnline in
            if isOnline, let self, reach != .connected { retry() }
        }
    }

    func observe(_ action: @escaping (News) -> Void) { observers.append(action) }
    private func notify(_ news: News) { for observer in observers { observer(news) } }

    // MARK: Members

    var memberCore: (any MemberRemoteCore)? {
        guard reach == .connected, connection.isOnline, let linked, linked === wanted else { return nil }
        return linked.memberService
    }

    func blockMembers(while blocked: @escaping @MainActor () -> Bool) {
        memberBlocked = blocked
        follow(blocked) { [weak self] _ in self?.report() }
    }

    private var canSharePlayback: Bool {
        guard memberCore != nil, !memberBlocked(), !loadingMusic, !isControlling, !player.isElsewhere,
            player.canShareSong
        else { return false }
        return player.duration <= 0 || player.exactPosition < player.duration
    }

    private func obeyMember(_ command: FfiMemberCommand) {
        guard canSharePlayback, !isPreviewHeard(), activeID == ownID, ownListed?.movedAway != true, ownListed?.receipt?.settled != false,
            let index = player.queue.currentIndex,
            memberCommandMatches(
                command: command, songId: player.queue.current?.songID, queueIndex: UInt64(index),
                playing: player.state == .playing, durationMs: milliseconds(player.duration), canVolume: false)
        else { return }
        switch command.action {
        case .play: player.resume()
        case .pause: player.pause()
        case .next: player.next()
        case .previous: player.previous()
        case .seek(let milliseconds): player.seek(to: Double(milliseconds) / 1000)
        case .volume: return
        }
        report()
    }

    // MARK: Names

    func name(of id: String) -> String {
        guard let device = known.first(where: { $0.id == id }) else { return "" }
        return device.number.map { "\(device.name) (\($0))" } ?? device.name
    }

    func rename(_ name: String) throws {
        let name = String(name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(128))
        guard !name.isEmpty else { throw NameError.empty }
        connection.settings.deviceName = name
        // Without a connection, it is sent with the next one.
        guard reach == .connected, let linked else { return hasSentName = false }
        Task { try? await linked.connectRenameDevice(name: name) }
    }

    // MARK: Connection

    func screenChanged(isOnScreen: Bool) {
        self.isOnScreen = isOnScreen
        if isOnScreen {
            lingering?.cancel()
            // The core waits longer and longer between its tries.
            if linked != nil, reach != .connected { needsNewLink = true }
        }
        update()
    }

    /// Call after signing in or out, and when a session ends.
    func sessionChanged() { update() }

    func retry() {
        needsNewLink = true
        update()
    }

    /// Somebody pressed something outside of the app, and iOS lets it be awake for a moment.
    func wake() {
        if reach != .connected { needsNewLink = true }
        linger(for: "controls")
        update()
    }

    /// Nothing of one account counts for the next one.
    func close() async {
        lingering?.cancel()
        lingering = nil
        let core = linked
        linked = nil
        forgetOthers()
        known = []
        try? await core?.disconnectWs()
    }

    private var wanted: (any SessionCore)? {
        guard isOnScreen || player.isActive || isControlling || lingering != nil, !connection.settings.isOfflineOnly,
            case .signedIn = session.state
        else { return nil }
        return session.core
    }

    /// One step after the other, and every step looks at what is wanted by then. So the last change wins.
    private func update() {
        let time = isOnScreen ? nil : BackgroundTime("devices")
        let previous = changing
        changing = Task {
            await previous?.value
            await connectOrDisconnect()
            time?.end()
        }
    }

    private func connectOrDisconnect() async {
        if let linked, linked !== wanted || needsNewLink {
            self.linked = nil
            forgetOthers()
            try? await linked.disconnectWs()
        }
        needsNewLink = false
        if connection.settings.isOfflineOnly { reach = .offlineOnly } else if linked == nil { reach = .connecting }
        guard let core = wanted, linked == nil else { return }
        reach = .connecting
        linked = core
        core.setEventListener(listener: DeviceListener { [weak self, weak core] in self?.received($0, from: core) })
        do {
            do {
                try await core.connectWs(heartbeatIntervalSecs: 30)
            } catch FfiError.ServerHttp(status: 401, _) {
                // The session may have been renewed in this moment. The sync knows whether it has ended.
                await sync.syncNow()
                guard wanted === core else { return linked = nil }
                try await core.connectWs(heartbeatIntervalSecs: 30)
            }
        } catch {
            guard linked === core, reach != .connected else { return }
            reach = .failed(Self.text(error))
        }
    }

    private static func text(_ error: any Error) -> String {
        // An address that the server does not know leads to the website.
        if case FfiError.ServerHttp(status: 404, _) = error { return plainText(SignInError.notOffered) }
        if case FfiError.ServerHttp(status: 200, _) = error { return plainText(SignInError.notOffered) }
        return plainText(error)
    }

    private func forgetOthers() {
        let wasConnected = state != nil
        state = nil
        devices = []
        activeID = nil
        hasSentName = false
        ticking?.cancel()
        ticking = nil
        if wasConnected {
            notify(.state(FfiConnectState(connected: false, devices: [], activeDeviceId: nil, snapshots: [:])))
        }
    }

    // MARK: What happens

    private func received(_ change: PlayerService.Change) {
        switch change {
        case .moved: break
        case .state:
            if !player.isActive, !isOnScreen { startLingering() }
            update()
            tick()
            report()
        case .song, .seeked, .queue: report()
        }
    }

    /// Whoever paused the iPhone from elsewhere can also let it go on, as long as iOS allows.
    private func startLingering() { if linked != nil { linger(for: "paused") } }

    private func linger(for name: String) {
        guard lingering == nil else { return }
        let time = BackgroundTime(name) { [weak self] in self?.lingering?.cancel() }
        lingering = Task {
            try? await Task.sleep(for: linger)
            lingering = nil
            update()
            time.end()
        }
    }

    private func received(_ news: DeviceNews, from core: (any SessionCore)?) {
        guard let core, core === linked, core === session.core else { return }
        switch news {
        case .state(let state): received(state)
        case .event(.command(let sender, let command)): obey(command, from: sender)
        case .event(.memberCommand(let command)): obeyMember(command)
        case .event(.playbackUpdated(let id, let music)):
            guard id != ownID else { return }
            // The next list may take a while.
            if let index = devices.firstIndex(where: { $0.deviceId == id }) { devices[index].snapshot = music }
            notify(.heard(id, music))
        case .event(.deviceList): break
        }
    }

    private func received(_ new: FfiConnectState) {
        let isNew = new.connected && reach != .connected
        if new.connected { reach = .connected } else if reach == .connected { reach = .connecting }
        state = new.connected ? new : nil
        known = meetDevices(known: known, online: new.devices, here: ownID)
        let order = Dictionary(uniqueKeysWithValues: known.enumerated().map { ($1.id, $0) })
        devices = new.devices.filter { $0.deviceId != ownID }.map {
            var device = $0
            device.snapshot = new.snapshots[device.deviceId] ?? device.snapshot
            return device
        }.sorted { order[$0.deviceId, default: .max] < order[$1.deviceId, default: .max] }
        activeID = new.connected ? new.activeDeviceId : nil
        if !new.connected { hasSentName = false }
        tick()
        if isNew { send() }
        if let me = new.devices.first(where: { $0.deviceId == ownID }), me.name != ownName, !hasSentName {
            hasSentName = true
            Task { [linked, ownName] in try? await linked?.connectRenameDevice(name: ownName) }
        }
        notify(.state(new))
    }

    private func obey(_ command: FfiConnectCommand, from sender: String) {
        switch command {
        case .play: player.resume()
        case .pause:
            if refusesPause(sender) { break }
            player.pause()
            onMusic(command, sender)
        case .togglePlay: player.togglePlay()
        case .next: player.next()
        case .previous: player.previous()
        case .seek(let milliseconds): player.seek(to: Double(milliseconds) / 1000)
        case .setShuffle(let on): player.setShuffled(on)
        case .setRepeat(let mode): player.setRepeatMode(PlayQueue.RepeatMode(mode))
        case .jumpToQueueIndex(let index):
            let entries = player.queue.entries
            if entries.indices.contains(Int(index)) { player.jump(to: entries[Int(index)].id) }
        case .removeFromQueue(let index, let song):
            let entries = player.queue.entries
            if let row = connectRowToRemove(queue: entries.map(\.songID), index: index, songId: song) {
                player.remove(entries[Int(row)].id)
            }
        case .setEndless(let on): player.setEndless(on)
        // iOS lets no app change the volume.
        case .setVolume, .setMute: break
        case .loadQueue, .transferPlayback, .enqueueNext, .enqueueLast, .replaceUpcoming: onMusic(command, sender)
        }
        // Whoever asked shows what they asked for until they hear what became of it.
        report()
    }

    /// What the server knows of the music on this iPhone.
    var ownListed: FfiPlaybackSnapshot? {
        state?.snapshots[ownID] ?? state?.devices.first { $0.deviceId == ownID }?.snapshot
    }

    /// For a move.
    func newID() -> String { newMoveId(deviceId: ownID, nowMs: Int64(Date.now.timeIntervalSince1970 * 1000)) }

    // MARK: Reports

    /// What is loaded here, whether it plays or not.
    func ownMusic() -> FfiPlaybackSnapshot {
        playbackReport(
            queue: player.queue, songs: player.songs, position: player.exactPosition, duration: player.duration,
            isPlaying: player.isActive, volume: AVAudioSession.sharedInstance().outputVolume,
            isEndless: player.hasEndless,
            play: reporter.counter.snapshot, receipt: nil, now: .now)
    }

    /// Changes often come in groups, so this waits a moment.
    func report() {
        guard reach == .connected, reporting == nil else { return }
        reporting = Task {
            try? await Task.sleep(for: reportDelay)
            reporting = nil
            send()
        }
    }

    private func send() {
        guard reach == .connected, let linked else { return }
        var music = ownMusic()
        music.receipt = receipt()
        let volume: Bool? = canSharePlayback ? false : nil
        inOrder { [music] in try await linked.connectUpdateStateForMember(snapshot: music, volume: volume) }
    }

    /// The place, now and then.
    private func tick() {
        guard reach == .connected, player.isActive else {
            ticking?.cancel()
            return ticking = nil
        }
        guard ticking == nil else { return }
        ticking = Task { [weak self, interval] in
            while true {
                do { try await Task.sleep(for: interval) } catch { return }
                guard let self else { return }
                report()
            }
        }
    }

    // MARK: Sending

    /// False when it did not leave this iPhone.
    @discardableResult
    func send(_ command: FfiConnectCommand, to id: String) -> Task<Bool, Never> {
        tell { try await $0.connectSendCommand(targetDeviceId: id, command: command) }
    }

    /// False when it did not leave this iPhone.
    func tell(_ message: @escaping (any SessionCore) async throws -> Void) -> Task<Bool, Never> {
        guard reach == .connected, let linked else { return Task { false } }
        return inOrder { try await message(linked) }
    }

    @discardableResult
    private func inOrder(_ message: @escaping @MainActor () async throws -> Void) -> Task<Bool, Never> {
        let previous = sending
        let task = Task {
            _ = await previous?.value
            do { try await message() } catch { return false }
            return true
        }
        sending = task
        return task
    }
}

private enum DeviceNews: Sendable {
    case state(FfiConnectState)
    case event(FfiConnectEvent)
}

/// The core calls this on its own threads. News reach the main actor in the order they came.
private final class DeviceListener: CoreEventListener {
    private let deliver: @MainActor @Sendable (DeviceNews) -> Void

    init(deliver: @escaping @MainActor @Sendable (DeviceNews) -> Void) { self.deliver = deliver }

    func onConnectStateChanged(state: FfiConnectState) { send(.state(state)) }
    func onConnectEvent(event: FfiConnectEvent) { send(.event(event)) }
    func onSyncCompleted(report: FfiSyncReport) {}
    func onOutboxDrained(report: FfiDrainReport) {}
    func onCacheChanged(stats: FfiCacheStats) {}

    private func send(_ news: DeviceNews) {
        let received = ContinuousClock.now
        DispatchQueue.main.async { [deliver] in
            if case .event(let event) = news, !event.canDeliver(received: received) { return }
            deliver(news)
        }
    }
}
