/// Lets a few go at once, and the others in the order in which they came.
@MainActor
final class Turns {
    private let most: Int
    private var running = 0
    private var waiting: [CheckedContinuation<Void, Never>] = []

    init(most: Int) { self.most = most }

    /// Each needs its `end()`, also for a task that was cancelled.
    func take() async {
        if running < most { return running += 1 }
        // Whoever ends a turn hands it over, so `running` stays the same.
        await withCheckedContinuation { waiting.append($0) }
    }

    func end() {
        if waiting.isEmpty { running -= 1 } else { waiting.removeFirst().resume() }
    }
}
