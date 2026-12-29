import Observation
import SoulbeetCore

/// Looks for files by a text in the download services, without the catalog.
@MainActor @Observable
final class DirectSearch {
    var scope = FfiDirectScope.folders
    /// Those that can be asked. Nil until the server said.
    private(set) var services: [FfiDirectService]?
    /// The services are known, or nobody could say.
    private(set) var isSettled = false
    /// The ids of those that are not wanted.
    var unticked: Set<String> = [] { didSet { hasNoneTicked = false } }
    /// It should search with every service unticked.
    private(set) var hasNoneTicked = false
    let picks: SourcePicks
    @ObservationIgnored private let core: () -> (any SessionCore)?
    /// Counts the accounts.
    @ObservationIgnored private var turn = 0

    init(core: @escaping () -> (any SessionCore)?) {
        self.core = core
        picks = SourcePicks(staysOpen: true, core: core)
    }

    /// Without searching. What was found for other words is gone.
    func open() {
        picks.hide()
        hasNoneTicked = false
    }

    func lookForServices() async {
        let turn = turn
        let found = try? await core()?.directSearchServices()
        guard turn == self.turn else { return }
        services = found ?? services
        isSettled = true
    }

    func search(_ words: String) {
        hasNoneTicked = false
        guard let words = words.trimmingCharacters(in: .whitespacesAndNewlines).unlessBlank else { return picks.hide() }
        // Without them, the core asks for all by itself.
        let known = services ?? []
        let ticked = known.map(\.id).filter { !unticked.contains($0) }
        guard known.isEmpty || !ticked.isEmpty else { return hasNoneTicked = true }
        let target = FfiPickTarget.words(text: words, scope: scope, services: ticked)
        if picks.target == target, picks.view?.searching == true { return }
        picks.open(target)
    }

    /// Another server has other services.
    func close() {
        turn += 1
        picks.close()
        services = nil
        isSettled = false
        hasNoneTicked = false
    }
}
