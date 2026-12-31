import Foundation
import Observation
import SoulbeetCore

/// Moves the music to another device or brings it here. The rules are the core's.
/// The music pauses where it was, and nothing says that it plays elsewhere before that device has answered.
@MainActor
@Observable
final class MusicMover {
    /// The device has music of its own. The listener says what should play there.
    struct Question: Equatable {
        let device: FfiMoveEnd
        let held: FfiPlaybackSnapshot
        /// What `move(to:replacing:)` needs to hear before this music gives way.
        var givesWay: String { songThere(snapshot: held) ?? "" }
    }

    /// Without `isMoving`, nobody has answered, and the listener decides.
    private(set) var open: FfiDeviceMove? {
        didSet {
            guard open?.isMoving != true else { return }
            time?.end()
            time = nil
        }
    }
    private(set) var question: Question?

    /// The device that is controlled, and what it plays.
    @ObservationIgnored var controlled: () -> (device: FfiMoveEnd, music: FfiPlaybackSnapshot)? = { nil }
    @ObservationIgnored var onArrived: (FfiMoveEnd) -> Void = { _ in }
    @ObservationIgnored var onControl: (String) -> Void = { _ in }
    /// The iPhone shows its own music again.
    @ObservationIgnored var onBack: () -> Void = {}

    @ObservationIgnored private var time: BackgroundTime?
    /// Music that was brought here from a device that was away and may still play it.
    @ObservationIgnored private var taken: Taken?
    private struct Taken {
        let device: String
        let songs: Set<String>
        /// The server asked for a pause before it was clear what that device plays.
        var isPauseWaiting = false
        var hasPlayed = false
    }

    private let devices: DeviceService
    private let arriving: ArrivingMusic
    private let player: PlayerService
    private let reporter: PlayReporter
    private let clock: () -> UInt64
    /// Milliseconds.
    private let wait: (UInt64) async throws -> Void

    init(
        devices: DeviceService, arriving: ArrivingMusic, player: PlayerService, reporter: PlayReporter,
        clock: @escaping () -> UInt64 = runningMilliseconds,
        wait: @escaping (UInt64) async throws -> Void = { try await Task.sleep(for: .milliseconds($0)) }
    ) {
        self.devices = devices
        self.arriving = arriving
        self.player = player
        self.reporter = reporter
        self.clock = clock
        self.wait = wait
        arriving.isAskedHere = { [weak self] in self.map { $0.open != nil && $0.open?.to == nil } ?? false }
        arriving.onArrival = { [weak self] in
            self?.forget()
            self?.taken = nil
            self?.onBack()
        }
        devices.refusesPause = { [weak self] in self?.refusesPause(from: $0) ?? false }
        devices.observe { [weak self] in self?.received($0) }
        player.observe { [weak self] in if case .state = $0 { self?.playerChanged() } }
    }

    // MARK: What the listener does

    /// The iPhone's own id brings the music here. `replacing` is the music that the listener agreed to lose
    /// there, see `Question.givesWay`. If other music is there by now, the question comes again.
    func move(to id: String, replacing: String? = nil) {
        if id == devices.ownID { return bring(replacing: replacing) }
        let controlled = controlled()
        guard !isBusy, id != controlled?.device.deviceId else { return }
        let shown = controlled?.music ?? devices.ownMusic()
        let to = end(id)
        switch onDeviceTap(deviceId: id, devices: devices.devices, movingSong: songThere(snapshot: shown)) {
        case .control:
            question = nil
            return onControl(id)
        case .nothing:
            let name = to?.name ?? devices.name(of: id)
            question = nil
            return tellNotReached(name)
        case .ask:
            if let to, let held = devices.devices.first(where: { $0.deviceId == id })?.snapshot,
                asks(to, held, replacing)
            {
                return
            }
        case .move: break
        }
        guard let to else { return }
        // Music that waits for a device that did not answer still plays for the listener.
        let isPlaying = open?.playing ?? shown.isPlaying
        send(to, isPlaying: isPlaying) { [clock, devices] in
            newMove(id: devices.newID(), from: controlled?.device, to: to, sent: $0, nowMs: clock())
        }
    }

    /// Once more, after nobody has answered.
    func moveAgain() {
        guard let open, !isBusy else { return }
        // The listener has agreed already, and the other device may have paused by now.
        guard let to = open.to else {
            return bring(replacing: songThere(snapshot: devices.ownMusic()) ?? "", isPlaying: open.playing)
        }
        guard end(to.deviceId) != nil else { return tellNotReached(to.name) }
        send(to, isPlaying: open.playing) { [clock, devices] _ in
            SoulbeetCore.moveAgain(music: open, id: devices.newID(), nowMs: clock())
        }
    }

    /// The listener does not wait any longer. The music goes on where it was.
    func stay() {
        guard let open else { return }
        forget()
        guard let from = open.from else { return player.resume() }
        Task { if await !devices.send(.play, to: from.deviceId).value { tellNotReached(from.name) } }
    }

    func closeQuestion() { question = nil }

    /// Something else was chosen. No answer counts any more.
    func forget() {
        question = nil
        open = nil
    }

    /// Call when the account changes.
    func close() {
        forget()
        taken = nil
    }

    func tellNotReached(_ name: String) { player.tell(notReachedText(name)) }

    // MARK: Moving

    private var isBusy: Bool { open?.isMoving == true }

    private func end(_ id: String) -> FfiMoveEnd? {
        guard devices.devices.contains(where: { $0.deviceId == id }) else { return nil }
        return FfiMoveEnd(deviceId: id, name: devices.name(of: id))
    }

    private func asks(_ device: FfiMoveEnd, _ held: FfiPlaybackSnapshot, _ replacing: String?) -> Bool {
        let new = Question(device: device, held: held)
        guard replacing != new.givesWay else { return false }
        question = new
        return true
    }

    private func send(_ to: FfiMoveEnd, isPlaying: Bool, _ move: (FfiPlaybackSnapshot) -> FfiDeviceMove) {
        var music: FfiPlaybackSnapshot
        if let controlled = controlled() {
            // The server pauses that device.
            music = controlled.music
        } else {
            arriving.musicChosen()
            player.pause()
            music = devices.ownMusic()
        }
        // Paused by now, but it goes there as it was.
        music.isPlaying = isPlaying
        music.receipt = nil
        let new = move(music)
        ask(new) { [music] in
            try await $0.connectTransferPlaybackTo(targetDeviceId: to.deviceId, snapshot: music, moveId: new.id)
        }
    }

    /// Brings the music of the controlled device, or of the one that plays.
    private func bring(replacing: String?, isPlaying: Bool? = nil) {
        guard !isBusy else { return }
        let controlled = controlled()
        let active = devices.activeID.flatMap { $0 == devices.ownID ? nil : $0 }
        guard let from = controlled?.device ?? active.flatMap(end) else { return }
        let shown = controlled?.music ?? devices.devices.first { $0.deviceId == from.deviceId }?.snapshot
        guard var music = shown, let song = songThere(snapshot: music) else { return onBack() }
        if let isPlaying { music.isPlaying = isPlaying }
        music.receipt = nil
        var own = devices.ownMusic()
        own.movedAway = isMovedAway(own: own, listed: devices.ownListed)
        if case .own = musicThere(held: own, movingSong: song),
            asks(FfiMoveEnd(deviceId: devices.ownID, name: ""), own, replacing)
        {
            return
        }
        guard active == from.deviceId else {
            // The server would bring the music of the active device, not the one that is shown.
            let isAway = end(from.deviceId) == nil
            arriving.take(music, from: from.deviceId)
            if isAway { taken = Taken(device: from.deviceId, songs: Set(music.queueSongIds + [song])) }
            return
        }
        arriving.musicChosen()
        ask(newMove(id: devices.newID(), from: from, to: nil, sent: music, nowMs: clock())) {
            try await $0.connectClaimActive()
        }
    }

    private func ask(_ move: FfiDeviceMove, _ message: @escaping (any SessionCore) async throws -> Void) {
        question = nil
        taken = nil
        if time == nil { time = BackgroundTime("move") }
        open = move
        let sent = devices.tell(message)
        Task { if await !sent.value { unanswered(move.id) } }
        Task {
            try? await wait(moveAnswerDueIn(music: move, nowMs: clock()))
            unanswered(move.id)
        }
    }

    private func unanswered(_ id: String) {
        if open?.id == id, open?.isMoving == true { open?.isMoving = false }
    }

    // MARK: Answers

    private func received(_ news: DeviceService.News) {
        switch news {
        case .heard(let id, let music):
            if let open { learn(moveHeard(music: open, deviceId: id, said: music)) }
            checkTaken(id, music)
        case .state(let state):
            // An empty list only means that the connection is new.
            guard state.connected, !state.devices.isEmpty else { return }
            if let open { learn(moveListed(music: open, devices: devices.devices)) }
            for device in devices.devices { if let music = device.snapshot { checkTaken(device.deviceId, music) } }
        }
    }

    private func learn(_ news: FfiMoveNews) {
        if open != news.music { open = news.music }
        switch news.answer {
        case .open: break
        case .gone: unanswered(news.music.id)
        case .overtaken: forget()
        case .confirmed: confirm(news.music)
        }
    }

    private func confirm(_ move: FfiDeviceMove) {
        Task {
            try? await wait(moveShownFor(music: move, nowMs: clock()))
            guard open?.id == move.id, let to = open?.to else { return }
            // The song counts there now.
            if open?.from == nil { reporter.startFresh() }
            forget()
            onArrived(to)
        }
    }

    private func playerChanged() {
        if player.isActive {
            taken?.hasPlayed = true
            // Somebody pressed Play here. The answer comes too late.
            if open != nil { forget() }
        } else if taken?.hasPlayed == true, !player.isHeld {
            taken = nil
        }
    }

    // MARK: Music taken from a device that was away

    /// The server pauses whoever played before a device that comes back playing. But its music is here now.
    private func refusesPause(from id: String) -> Bool {
        guard taken?.device == id, player.isActive || player.isHeld else { return false }
        taken?.isPauseWaiting = true
        if let music = devices.devices.first(where: { $0.deviceId == id })?.snapshot { checkTaken(id, music) }
        return taken != nil
    }

    private func checkTaken(_ id: String, _ music: FfiPlaybackSnapshot) {
        guard let taken, taken.device == id, music.isPlaying else { return }
        if let song = songThere(snapshot: music), taken.songs.contains(song) {
            self.taken?.isPauseWaiting = false
            devices.send(.pause, to: id)
            devices.report()
        } else {
            // Somebody started other music there.
            self.taken = nil
            if taken.isPauseWaiting { player.pause() }
        }
    }
}
