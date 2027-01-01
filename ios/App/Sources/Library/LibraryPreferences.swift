import Observation
import SoulbeetCore

/// What the account allows: music that others share, and looking up when each word is sung. The server keeps it.
@MainActor
@Observable
final class LibraryPreferences {
    enum Choice { case shares, wordTiming }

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

    /// Asks each time: another device may have changed it.
    func load() async {
        guard saving == nil, let core = core() else { return }
        turn += 1
        let mine = turn
        let answer = try? await core.getLibraryPreferences()
        guard mine == turn else { return }
        isMissing = answer == nil
        guard let answer else { return }
        notSaved = nil
        known = [:]
        known[.shares] = answer.acceptShares
        known[.wordTiming] = answer.lrclibWordTiming
    }

    func set(_ choice: Choice, _ on: Bool) async {
        guard saving == nil, let before = known[choice], before != on, let core = core() else { return }
        turn += 1
        let mine = turn
        (saving, wanted, notSaved) = (choice, on, nil)
        let saved: Bool? =
            switch choice {
            case .shares: try? await core.setAcceptShares(acceptShares: on)
            case .wordTiming: try? await core.setLrclibWordTiming(enabled: on)
            }
        guard mine == turn else { return }
        saving = nil
        if let saved { known[choice] = saved } else { notSaved = choice }
    }

    /// Call when the account changes.
    func close() {
        turn += 1
        (isMissing, saving, notSaved, known) = (false, nil, nil, [:])
    }
}
