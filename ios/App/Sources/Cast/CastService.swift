import Foundation
import Observation
import SoulbeetCore

/// Moves the iPhone's music to a Google Cast speaker and back.
@MainActor
@Observable
final class CastService {
    enum State: Equatable {
        case none
        case connecting(CastSpeaker)
        case on(CastSpeaker)
        /// The speaker does not answer. It may still play.
        case reconnecting(CastSpeaker)
    }

    private(set) var state = State.none
    /// Of the speaker, between 0 and 1.
    private(set) var volume: Double?
    /// The app is open, with nothing of iOS over it.
    var isInFront = false
    /// How often `pressed` changed the volume.
    private(set) var presses = 0
    /// It did not answer for minutes while nobody looked. It is looked for again when the app is opened.
    private(set) var isGivenUp = false
    /// The silent track plays, so the app does not sleep in the background.
    @ObservationIgnored var staysAwake = false {
        didSet {
            guard staysAwake != oldValue, !isOnScreen, case .reconnecting(let speaker) = state else { return }
            if staysAwake { tryAgain(speaker) } else { waiting?.cancel() }
        }
    }
    let finder: CastFinder

    /// The speaker with the music.
    var speaker: CastSpeaker? {
        switch state {
        case .on(let speaker), .reconnecting(let speaker): speaker
        case .none, .connecting: nil
        }
    }

    /// The one that has the music.
    @ObservationIgnored private var engine: CastEngine?
    /// The one that is asked.
    @ObservationIgnored private var asked: CastEngine?
    /// The speaker with the music does not answer.
    @ObservationIgnored private var isLost = false
    @ObservationIgnored private var waiting: Task<Void, Never>?
    @ObservationIgnored private var isOnScreen = true
    private var isAwake: Bool { isOnScreen || staysAwake }

    @ObservationIgnored private let player: PlayerService
    @ObservationIgnored private let connection: Connection
    @ObservationIgnored private let memory: CastMemory
    @ObservationIgnored private let open: (CastSpeaker) -> any CastChannel
    @ObservationIgnored private let limits: (answer: Duration, again: Duration, pause: Duration)

    init(
        player: PlayerService, connection: Connection, memory: CastMemory = CastMemory(defaults: nil),
        finder: CastFinder = CastFinder(),
        open: @escaping (CastSpeaker) -> any CastChannel = { $0.open() },
        limits: (answer: Duration, again: Duration, pause: Duration) = (.seconds(10), .seconds(15), .seconds(1))
    ) {
        self.player = player
        self.connection = connection
        self.memory = memory
        self.finder = finder
        self.open = open
        self.limits = limits
        follow({ connection.settings.isOfflineOnly }) { [weak self] isOn in
            if isOn { self?.leave(paused: true) }
        }
    }

    // MARK: Moving

    func move(to speaker: CastSpeaker) {
        if case .connecting = state { return }
        guard self.speaker != speaker, !connection.settings.isOfflineOnly else { return }
        let before = self.speaker
        state = .connecting(speaker)
        waiting?.cancel()
        waiting = Task {
            let canLeave = await player.canLeave()
            guard !Task.isCancelled else { return }
            guard canLeave else {
                player.tell("Your server does not let speakers play its music.")
                return stay(on: before)
            }
            ask(speaker, before)
            do { try await Task.sleep(for: limits.answer) } catch { return }
            notReached(speaker, before)
        }
    }

    private func ask(_ speaker: CastSpeaker, _ before: CastSpeaker?) {
        let new = CastEngine()
        asked = new
        new.onReady = { [weak self] in self?.reached(speaker) }
        new.onLost = { [weak self] _ in self?.notReached(speaker, before) }
        new.connect(open(speaker))
    }

    private func reached(_ speaker: CastSpeaker) {
        guard let new = asked else { return }
        let old = engine
        take(new, speaker)
        player.setEngine(new, isElsewhere: true)
        old?.quit()
    }

    private func take(_ new: CastEngine, _ speaker: CastSpeaker) {
        waiting?.cancel()
        asked = nil
        engine = new
        new.onReady = { [weak self] in self?.back(on: speaker) }
        new.onLost = { [weak self] in self?.lost(speaker, $0) }
        new.onVolume = { [weak self] in self?.volume = $0 }
        volume = new.volume
        isLost = false
        isGivenUp = false
        state = .on(speaker)
        remember()
    }

    private func remember() {
        guard let speaker, let session = engine?.session else { return }
        memory.save(.init(speaker: speaker.id, session: session, date: .now))
    }

    /// Call at the start, when the queue is back. The speaker may still play what the app had started.
    func resume() {
        guard state == .none, !player.isActive, !connection.settings.isOfflineOnly, let entry = memory.load() else {
            return memory.clear()
        }
        waiting?.cancel()
        waiting = Task {
            finder.start()
            defer { finder.stop() }
            let end = ContinuousClock.now + limits.answer
            var found: CastSpeaker?
            while found == nil, ContinuousClock.now < end {
                found = finder.speakers.first { $0.id == entry.speaker }
                do { if found == nil { try await Task.sleep(for: limits.pause / 5) } } catch { return }
            }
            guard let found, state == .none, !player.isActive else { return forget() }
            join(found, entry.session)
            do { try await Task.sleep(for: limits.answer) } catch { return }
            forget()
        }
    }

    private func join(_ speaker: CastSpeaker, _ session: String) {
        let new = CastEngine()
        asked = new
        new.onFound = { [weak self, weak new] found in
            guard let self, let new, asked === new, let song = player.adopt(new, found) else { return nil }
            take(new, speaker)
            return song
        }
        new.onLost = { [weak self] _ in self?.forget() }
        new.connect(open(speaker), joining: session)
    }

    /// The music there is not ours any more. It plays on.
    private func forget() {
        waiting?.cancel()
        asked?.disconnect()
        asked = nil
        memory.clear()
    }

    private func notReached(_ speaker: CastSpeaker, _ before: CastSpeaker?) {
        guard asked != nil else { return }
        waiting?.cancel()
        asked?.quit()
        asked = nil
        player.tell("Couldn’t reach \(shortName(speaker.name)). Nothing was changed.")
        stay(on: before)
    }

    /// The music did not move. The speaker that has it may have been lost meanwhile.
    private func stay(on speaker: CastSpeaker?) {
        guard let speaker else { return state = .none }
        state = isLost ? .reconnecting(speaker) : .on(speaker)
        if isLost, isAwake { tryAgain(speaker) }
    }

    /// Another Soulbeet device has the music now.
    func release() { leave(paused: true) }

    /// The music goes on here, or stays paused.
    func moveBack() { leave(paused: false) }

    private func leave(paused: Bool) {
        waiting?.cancel()
        waiting = nil
        asked?.quit()
        asked = nil
        state = .none
        volume = nil
        isLost = false
        isGivenUp = false
        memory.clear()
        guard let old = engine else { return }
        engine = nil
        if paused { player.pause() }
        player.playHere()
        old.quit()
    }

    /// Before the account is closed.
    func close() {
        leave(paused: true)
    }

    // MARK: Losing it

    private func lost(_ speaker: CastSpeaker, _ loss: CastEngine.Loss) {
        guard engine != nil else { return }
        let name = shortName(speaker.name)
        switch loss {
        case .connection:
            isLost = true
            // Another one is asked right now. Or it is looked for already.
            guard state == .on(speaker) else { return }
            state = .reconnecting(speaker)
            if isAwake { tryAgain(speaker) }
        case .takenOver:
            leave(paused: true)
            player.tell("\(name) is playing something else.")
        case .closed:
            leave(paused: true)
            player.tell("\(name) stopped playing.")
        }
    }

    private func tryAgain(_ speaker: CastSpeaker) {
        waiting?.cancel()
        isGivenUp = false
        // Outside of the app, nobody waits for it.
        let end = ContinuousClock.now + limits.again * (isOnScreen ? 1 : 8)
        waiting = Task {
            while ContinuousClock.now < end {
                guard let engine else { return }
                engine.connect(open(speaker), joining: engine.session)
                do { try await Task.sleep(for: limits.pause * 5) } catch { return }
            }
            guard !Task.isCancelled else { return }
            guard isOnScreen else { return isGivenUp = true }
            leave(paused: true)
            player.tell("Lost the connection to \(shortName(speaker.name)). It may still be playing.")
        }
    }

    private func back(on speaker: CastSpeaker) {
        isLost = false
        isGivenUp = false
        // Another one is asked right now.
        guard state == .reconnecting(speaker) else { return }
        waiting?.cancel()
        state = .on(speaker)
    }

    /// Call when somebody waits for the speaker.
    func lookAgain() { if case .reconnecting(let speaker) = state { tryAgain(speaker) } }

    /// iOS closes the line while the app sleeps. That is not the speaker's fault.
    func screenChanged(isOnScreen: Bool) {
        guard self.isOnScreen != isOnScreen else { return }
        self.isOnScreen = isOnScreen
        if !isOnScreen { remember() }
        guard case .reconnecting(let speaker) = state else { return isOnScreen ? engine?.look() ?? () : () }
        if isAwake { tryAgain(speaker) } else { waiting?.cancel() }
    }

    func setVolume(_ level: Double) {
        volume = level
        engine?.setVolume(level)
    }

    /// Whether the iPhone's volume buttons belong to the speaker now.
    var takesButtons: Bool {
        guard isInFront, volume != nil, case .on = state else { return false }
        return true
    }

    /// The iPhone's volume buttons: 20 steps from silent to loud.
    func pressed(_ steps: Int) {
        guard let volume else { return }
        setVolume(min(max((volume * 20).rounded() + Double(steps), 0), 20) / 20)
        presses += 1
    }
}
