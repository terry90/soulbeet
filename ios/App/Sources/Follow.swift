import Observation

/// Reports every new value of something observable, until it is nil because its owner is gone.
@MainActor
func follow<Value: Equatable>(
    _ value: @escaping @MainActor () -> Value?, _ action: @escaping @MainActor (Value) -> Void
) {
    Follower(value, action).watch()
}

@MainActor
private final class Follower<Value: Equatable> {
    private let value: @MainActor () -> Value?
    private let action: @MainActor (Value) -> Void
    private var last: Value?

    init(_ value: @escaping @MainActor () -> Value?, _ action: @escaping @MainActor (Value) -> Void) {
        self.value = value
        self.action = action
        last = value()
    }

    func watch() {
        let now = withObservationTracking(value) {
            // This comes just before the change. The task keeps the follower until then.
            Task { @MainActor in self.watch() }
        }
        guard let now, now != last else { return }
        last = now
        action(now)
    }
}
