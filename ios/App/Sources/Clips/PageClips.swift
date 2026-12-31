import Foundation
import Observation
import SoulbeetCore

/// What one page knows of the previews of its songs, for as long as it is open. The core says when to ask.
@MainActor
@Observable
final class PageClips {
    /// What the page shows.
    struct Sight: Equatable {
        /// Of the songs that are not in the library, from top to bottom.
        var keys: [String] = []
        /// Those of the search that found them.
        var words: String?
        /// False while the listener types or the page loads.
        var isSettled = false
        var isOnline = true
        /// Nothing covers it, and it has buttons.
        var isShown = false
    }

    @ObservationIgnored var find: (FfiClipAsk) async -> FfiClipAnswer? = { _ in nil }

    @ObservationIgnored private var sight = Sight()
    /// How many rows of a song are on the screen.
    @ObservationIgnored private var seen: [String: Int] = [:]
    @ObservationIgnored private lazy var rows = FfiClipRows(region: region)
    @ObservationIgnored private var waiting: Task<Void, Never>?
    /// The rows of the core do not tell when they change.
    private var version = 0

    private let region: String?
    private let clock: () -> UInt64
    /// Milliseconds.
    private let wait: (UInt64) async throws -> Void

    init(
        region: String? = Locale.current.region?.identifier, clock: @escaping () -> UInt64 = runningMilliseconds,
        wait: @escaping (UInt64) async throws -> Void = { try await Task.sleep(for: .milliseconds($0)) }
    ) {
        self.region = region
        self.clock = clock
        self.wait = wait
    }

    func state(of key: String?) -> FfiRowClip {
        _ = version
        return rows.state(key: key)
    }

    func clip(_ key: String) -> FfiClip? { rows.clip(key: key) }

    func look(at new: Sight) {
        guard new != sight else { return }
        sight = new
        rows.setOffline(offline: !new.isOnline)
        if new.isSettled { rows.settle(words: new.words, nowMs: clock()) } else { rows.unsettle() }
        version += 1
        see()
    }

    /// A row came onto the screen, or left it.
    func row(_ key: String, isSeen: Bool) {
        seen[key, default: 0] += isSeen ? 1 : -1
        see()
    }

    private func see() {
        rows.see(keys: sight.isShown ? sight.keys.filter { seen[$0, default: 0] > 0 } : [], nowMs: clock())
        goOn()
    }

    private func goOn() {
        waiting?.cancel()
        switch rows.next(nowMs: clock()) {
        case .ask(let number, let ask):
            // Never cancelled: the core waits for the end of every question.
            Task { [weak self, find] in
                let answer = await find(ask)
                self?.answered(number, answer)
            }
        case .wait(let time):
            waiting = Task { [weak self, wait] in
                do { try await wait(time) } catch { return }
                if !Task.isCancelled { self?.goOn() }
            }
        case .rest: break
        }
    }

    private func answered(_ number: UInt64, _ answer: FfiClipAnswer?) {
        rows.answered(number: number, answer: answer, nowMs: clock())
        version += 1
        goOn()
    }
}
