import Observation
import SoulbeetCore

/// What the account allows: music that others share, looking up when each word is sung, and deleting songs with one star.
/// The server keeps it.
@MainActor
@Observable
final class LibraryPreferences {
    enum Choice { case shares, wordTiming, oneStar }

    private(set) var isLoading = false
    /// The last look did not work.
    private(set) var isMissing = false
    /// The choice on its way to the server.
    private(set) var saving: Choice?
    /// The last change was refused, and the old choice is back.
    private(set) var notSaved: Choice?
    private var known: [Choice: Bool] = [:]
    private var wanted = false

    /// Only the answer to the latest question counts.
    @ObservationIgnored private var turn = 0
    @ObservationIgnored private let core: () -> (any SessionCore)?

    init(core: @escaping () -> (any SessionCore)?) { self.core = core }

    /// Nil until the server has answered, or when it does not offer this.
    func isOn(_ choice: Choice) -> Bool? { saving == choice ? wanted : known[choice] }

    /// Nobody can say what the account has.
    func isUnsure(_ choice: Choice) -> Bool { isOn(choice) == nil && !isLoading }

    /// Asks each time: another device may have changed it.
    func load() async {
        guard saving == nil, let core = core() else { return }
        turn += 1
        let mine = turn
        isLoading = true
        let answer = try? await core.getLibraryPreferences()
        guard mine == turn else { return }
        isLoading = false
        isMissing = answer == nil
        // The same answer tells it. After a failed one, it is not certain any more.
        known[.oneStar] = core.oneStarDeletionRead()
        guard let answer else { return }
        notSaved = nil
        known[.shares] = answer.acceptShares
        known[.wordTiming] = answer.lrclibWordTiming
    }

    func set(_ choice: Choice, _ on: Bool) async {
        guard saving == nil, let before = known[choice], before != on, let core = core() else { return }
        turn += 1
        let mine = turn
        (isLoading, saving, wanted, notSaved) = (false, choice, on, nil)
        var now: Bool? = before
        switch choice {
        case .shares: now = (try? await core.setAcceptShares(acceptShares: on)) ?? before
        case .wordTiming: now = (try? await core.setLrclibWordTiming(enabled: on)) ?? before
        case .oneStar:
            try? await core.setOneStarDeletion(on: on)
            now = core.oneStarDeletionRead()
        }
        guard mine == turn else { return }
        saving = nil
        known[choice] = now
        if now == before { notSaved = choice }
    }

    /// Call when the account changes.
    func close() {
        turn += 1
        (isLoading, isMissing, saving, notSaved, known) = (false, false, nil, nil, [:])
    }
}
