import Observation
import SoulbeetCore

/// Looks for files by a text in the download services, without the catalog. Nothing is sent before `search()`.
@MainActor @Observable
final class DirectSearch {
    /// Search shows it in the place of the music.
    private(set) var isOpen = false
    /// Apart from those of the music, whose rows stay for their own.
    var words = ""
    var scope = FfiDirectScope.folders
    /// Those that can be asked. Nil until the server said.
    private(set) var services: [FfiDirectService]?
    /// The server has none that looks for a text.
    var hasNoServices: Bool { services?.isEmpty == true }
    /// The services are known, or nobody could say.
    private(set) var isSettled = false
    /// The ids of those that are not wanted.
    var unticked: Set<String> = [] { didSet { hasNoneTicked = false } }
    /// It should search with every service unticked.
    private(set) var hasNoneTicked = false
    let picks: SourcePicks
    /// The words and the scope of the music when the listener last turned here.
    @ObservationIgnored private var cameFrom: (words: String, scope: FfiDirectScope?)?
    @ObservationIgnored private let core: () -> (any SessionCore)?
    /// Counts the accounts.
    @ObservationIgnored private var turn = 0

    init(core: @escaping () -> (any SessionCore)?) {
        self.core = core
        picks = SourcePicks(staysOpen: true, core: core)
    }

    /// With what the music was searched for, and the filter that was on. They come along once, so what
    /// was changed here is still there the next time. What was found for other words is gone.
    func open(with words: String, tab: SearchTab) {
        isOpen = true
        let from: (words: String, scope: FfiDirectScope?) = switch tab {
        case .tracks: (words, .files)
        case .albums: (words, .folders)
        case .all, .artists: (words, nil)
        }
        if let cameFrom, cameFrom == from { return }
        cameFrom = from
        scope = from.scope ?? scope
        guard words.unlessBlank != nil, words != self.words else { return }
        self.words = words
        picks.hide()
        hasNoneTicked = false
    }

    func leave() { isOpen = false }

    func lookForServices() async {
        guard picks.whyHeld() == nil else { return }
        let turn = turn
        let found = try? await core()?.directSearchServices()
        guard turn == self.turn else { return }
        services = found ?? services
        isSettled = true
    }

    /// Without words, it takes away what was found.
    func search() {
        hasNoneTicked = false
        guard let words = words.unlessBlank else { return picks.hide() }
        guard picks.whyHeld() == nil, !hasNoServices else { return }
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
        isOpen = false
        words = ""
        cameFrom = nil
        picks.close()
        services = nil
        isSettled = false
        hasNoneTicked = false
    }
}
