import Foundation
import Observation
import SoulbeetCore

/// The pages on which the source of a download is chosen. One that is put away comes back as it was.
@MainActor @Observable
final class SourcePicks {
    private struct Page {
        let id: Int
        let target: FfiPickTarget
        let handle: any SourcePickHandleProtocol
    }

    /// The page in sight.
    private(set) var view: FfiPickView?
    var target: FfiPickTarget? { current?.target }
    /// For everything but the buttons of the bar.
    var handle: (any SourcePickHandleProtocol)? { current?.handle }
    private var current: Page?
    @ObservationIgnored private var pages: [Page] = []
    @ObservationIgnored private var opened = 0
    @ObservationIgnored private var isSeen = true
    /// What was found stays after a download, and every search is a new one.
    @ObservationIgnored private let staysOpen: Bool
    @ObservationIgnored private let core: () -> (any SessionCore)?

    @ObservationIgnored var onQueued: (FfiPickTarget, FfiPickQueued) -> Void = { _, _ in }
    @ObservationIgnored var tell: (String) -> Void = { _ in }
    @ObservationIgnored var openTransfers: () -> Void = {}
    /// Why nothing can be searched for or sent now.
    @ObservationIgnored var whyHeld: () -> String? = { nil }

    init(staysOpen: Bool = false, core: @escaping () -> (any SessionCore)?) {
        self.staysOpen = staysOpen
        self.core = core
    }

    func open(_ target: FfiPickTarget, found: FfiPickFound? = nil) {
        guard let core = core() else { return tell("Still connecting to your library. Try again in a moment.") }
        // One that knows of songs on their way must not be forgotten.
        pages.removeAll { ($0.target != target || staysOpen) && !$0.handle.view().hasOpenSongs }
        let page: Page
        if !staysOpen, let kept = pages.first(where: { $0.target == target }) {
            kept.handle.openedAgain(found: found)
            page = kept
        } else {
            opened += 1
            let listener = Listener(picks: self, page: opened)
            page = Page(id: opened, target: target, handle: core.sourcePick(for: target, found: found, listener: listener))
            pages.append(page)
        }
        if let current, current.id != page.id { current.handle.putAway() }
        current = page
        view = page.handle.view()
    }

    /// A button of the bar. The core knows whether it is the second tap of a double tap.
    func press(_ action: FfiPickAction, heldFor time: Duration) {
        guard let handle else { return }
        let held = UInt64(max(0, time / .milliseconds(1)))
        guard handle.takesPress(action: action, heldMs: held), isOpen(action, in: handle.view()) else { return }
        switch action {
        case .download: handle.download()
        case .searchAgain: handle.searchAgain()
        case .cancel: _ = handle.leaveOtherSource()
        case .retry: handle.retry()
        case .otherSource: handle.chooseOtherSource()
        case .viewTransfers:
            if !staysOpen { hide() }
            openTransfers()
        }
    }

    /// Whether the button does something now.
    func isOpen(_ action: FfiPickAction, in view: FfiPickView) -> Bool {
        switch (action, view.bar) {
        case (.viewTransfers, _): true
        case (.cancel, _): !view.sending
        case (.searchAgain, _): whyHeld() == nil && !view.sending
        case (.download, .choose(let songs, _, _, let folderMissing)):
            whyHeld() == nil && !view.sending && songs > 0 && !folderMissing
        case (.retry, .result(let result)): whyHeld() == nil && !view.sending && result.retry > 0 && result.wait == nil
        case (.otherSource, .result(let result)): whyHeld() == nil && !view.sending && result.otherSource > 0
        default: false
        }
    }

    /// Whether the page can be seen, once it is open.
    func setSeen(_ isSeen: Bool) {
        guard isSeen != self.isSeen else { return }
        self.isSeen = isSeen
        if isSeen { handle?.cameIntoSight() } else { handle?.putAway() }
    }

    func hide() {
        current?.handle.putAway()
        current = nil
        view = nil
    }

    /// Forgets everything, as another account has other downloads.
    func close() {
        hide()
        pages = []
    }

    // MARK: News

    private func changed(_ id: Int) {
        guard let current, current.id == id else { return }
        view = current.handle.view()
    }

    private func answered(_ id: Int, _ queued: FfiPickQueued?) {
        guard let page = pages.first(where: { $0.id == id }) else { return }
        let isShown = current?.id == id
        if let queued {
            if staysOpen { changed(id) } else {
                pages.removeAll { $0.id == id }
                if isShown { hide() }
            }
            onQueued(page.target, queued)
            tell(queuedText(queued))
        } else {
            changed(id)
            if case .result(let result) = page.handle.view().bar, !(isShown && isSeen) { tell(resultHeading(result) + ".") }
        }
    }

    /// The core calls it from threads of its own.
    private final class Listener: SourcePickListener {
        private weak let picks: SourcePicks?
        private let page: Int

        init(picks: SourcePicks, page: Int) {
            self.picks = picks
            self.page = page
        }

        func onChanged() { Task { @MainActor [picks, page] in picks?.changed(page) } }
        func onAnswered(queued: FfiPickQueued?) { Task { @MainActor [picks, page] in picks?.answered(page, queued) } }
    }
}
