import Foundation
import Observation
import SoulbeetCore

/// The one preview of this iPhone, beside the queue and never part of it. The core has the rules for it.
@MainActor
@Observable
final class Clips {
    /// The row whose button stops it.
    struct Live: Equatable {
        let key: String
        let phase: FfiClipPhase
        /// When it is from another one than the row shows. The page can forget it before the end.
        let edition: String?
    }
    private(set) var live: Live?
    var isHeard: Bool { live?.phase == .playing }
    /// False when there is no button at all.
    var isOffered: Bool { offers() && !isElsewhere() }

    /// The attempt that was started last.
    private struct Attempt {
        var number: UInt64 = 0
        let key: String
        let address: URL
        let length: UInt64
        let edition: String?
        var heardSince: UInt64?
    }
    @ObservationIgnored private var last: Attempt?
    @ObservationIgnored private let attempts = FfiClipAttempts()
    @ObservationIgnored private var waking: Task<Void, Never>?

    private let player: PlayerService
    private let connection: Connection
    private let output: any ClipOutput
    private let offers: () -> Bool
    /// Another device or speaker plays, and this iPhone controls it.
    private let isElsewhere: () -> Bool
    /// Something else needs the sound of this iPhone, although its player is still.
    private let isOutputTaken: () -> Bool
    private let clock: () -> UInt64
    /// Milliseconds.
    private let wait: (UInt64) async throws -> Void
    private let core: () -> (any SessionCore)?

    init(
        player: PlayerService, connection: Connection, output: any ClipOutput, offers: @escaping () -> Bool,
        isElsewhere: @escaping () -> Bool = { false }, isOutputTaken: @escaping () -> Bool = { false },
        clock: @escaping () -> UInt64 = runningMilliseconds,
        wait: @escaping (UInt64) async throws -> Void = { try await Task.sleep(for: .milliseconds($0)) },
        core: @escaping () -> (any SessionCore)?
    ) {
        self.player = player
        self.connection = connection
        self.output = output
        self.offers = offers
        self.isElsewhere = isElsewhere
        self.isOutputTaken = isOutputTaken
        self.clock = clock
        self.wait = wait
        self.core = core
        output.onReport = { [weak self] in self?.received($0, $1) }
        player.onTouched = { [weak self] in self?.cut() }
        follow({ [weak self] in self?.isOffered }) { [weak self] in
            guard let self, !$0 else { return }
            if self.isElsewhere() { cut() } else { leave() }
        }
        follow({ connection.isOnline }) { [weak self] in if !$0 { self?.leave() } }
    }

    /// Nil when there was no answer.
    func find(_ ask: FfiClipAsk) async -> FfiClipAnswer? {
        guard isOffered, connection.isOnline else { return nil }
        return try? await core()?.findClips(ask: ask)
    }

    func phase(of key: String?) -> FfiClipPhase {
        guard let live, live.key == key else { return .idle }
        return live.phase
    }

    /// The listener is told from the tap to the end.
    func edition(of key: String?) -> String? { live?.key == key ? live?.edition : nil }

    /// How much of it was heard, up to 1.
    var part: Double {
        guard let last, let since = last.heardSince, last.length > 0 else { return 0 }
        let now = clock()
        return min(1, Double(now > since ? now - since : 0) / Double(last.length))
    }

    // MARK: What the listener does

    /// Starts the preview of this row, or stops it.
    func press(_ key: String, _ clip: (any FfiClipProtocol)?) {
        if live?.key == key { return leave() }
        guard isOffered, connection.isOnline, let clip, let address = secureURL(clip.address()) else { return }
        let seconds = clip.seconds()
        let isActive = player.isActive
        let steps = attempts.tap(key: key, seconds: seconds, musicPlays: isActive, nowMs: clock())
        last = Attempt(key: key, address: address, length: UInt64(seconds) * 1000, edition: clip.otherEdition())
        run(steps)
    }

    /// The page is gone or covered. The music goes on.
    func leave() { run(attempts.leave()) }

    /// The page in front has only these songs now.
    func keep(_ keys: [String]) { if let live, !keys.contains(live.key) { leave() } }

    /// Call when the account changes. The music stays as it is.
    func close() { cut() }

    private func cut() { run(attempts.cut()) }

    // MARK: -

    private func received(_ attempt: UInt64, _ report: FfiClipReport) {
        if attempt == last?.number, report == .ready || report == .sounding, giveUpIfLate() { return }
        run(attempts.report(attempt: attempt, report: report, nowMs: clock()))
        if report == .interrupted, live == nil { player.holdInterrupted() }
        if report == .sounding, attempt == last?.number, live?.phase == .playing { last?.heardSince = clock() }
    }

    /// What leaves the player now is heard a moment later, on some speakers much later.
    private func giveUpIfLate() -> Bool {
        let steps = attempts.tick(nowMs: clock() + output.delay)
        guard !steps.isEmpty else { return false }
        run(steps)
        return true
    }

    private func run(_ steps: [FfiClipStep]) {
        for step in steps {
            switch step {
            case .stop(let attempt): output.stop(attempt)
            case .start(let attempt):
                guard let address = last?.address else { break }
                last?.number = attempt
                output.load(address, attempt: attempt)
            case .pauseMusic: player.hold()
            case .sound(let attempt): sound(attempt)
            case .resumeMusic: player.letGo()
            }
        }
        show()
        if steps.contains(where: { if case .stop = $0 { true } else { false } }) { rest() }
    }

    private func sound(_ attempt: UInt64) {
        guard output.open() else { return received(attempt, .failed) }
        // Opening can take a while.
        if !giveUpIfLate() { output.play(attempt) }
    }

    private func show() {
        waking?.cancel()
        let now = clock()
        let phase = last.map { attempts.phase(key: $0.key, nowMs: now) } ?? .idle
        let new = phase == .idle ? nil : last.map { Live(key: $0.key, phase: phase, edition: $0.edition) }
        if new != live { live = new }
        guard let time = attempts.wakeIn(nowMs: now) else { return last = nil }
        waking = Task { [weak self, wait] in
            do { try await wait(time) } catch { return }
            guard !Task.isCancelled, let self else { return }
            run(attempts.tick(nowMs: clock()))
        }
    }

    /// Other apps may go on. Only in the next moment is it clear that nothing follows here.
    private func rest() {
        Task { if live == nil, !player.isActive, !isOutputTaken() { output.close() } }
    }
}
