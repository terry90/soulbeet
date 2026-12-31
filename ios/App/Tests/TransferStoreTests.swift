import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
struct TransferStoreTests {
    let core = FakeCore()

    private func open(_ snapshot: FfiTransferSnapshot) async -> TransferStore {
        core.answers.transfers = snapshot
        let store = TransferStore { [core] in core }
        await store.refresh()
        return store
    }

    @Test func countsWhatNeedsAttentionAndWhatIsRunning() async {
        let store = await open(.fake(active: 5, attention: 2))
        #expect(store.badge == 7 && store.note == "2 need attention · 5\u{A0}in\u{A0}progress")
        store.received(.fake(attention: 1))
        #expect(store.badge == 1 && store.note == "1 needs attention")
        store.received(.fake(active: 5))
        #expect(store.badge == 5 && store.note == "5\u{A0}in\u{A0}progress")
        store.received(.fake())
        #expect(store.badge == 0 && store.note == nil)
    }

    @Test func stopsOnlyWhatCanBeStopped() async {
        let group = FfiTransferGroup.fake("g", items: [.fake("a"), .fake("b", .inLibrary, canCancel: false), .fake("c")])
        let store = await open(.fake([group]))
        core.answers.transfersAfterStop = .fake()
        await store.stop(group)
        #expect(core.journal.all == ["stop a c"])
        #expect(store.snapshot?.groups.isEmpty == true && store.failure == nil && !store.isBusy(group))
    }

    @Test func aDownloadThatJustFinishedLeavesNoError() async {
        let group = FfiTransferGroup.fake("g", items: [.fake("a")])
        let store = await open(.fake([group]))
        core.answers.stopError = .TransferRefused(reason: .movedOn, gone: false)
        let done = FfiTransferItem.fake("a", .inLibrary, canCancel: false)
        core.answers.transfersAfterStop = .fake([.fake("g", .completed, ending: .inLibrary, items: [done])])
        await store.stop(group)
        #expect(store.failure == nil)
        #expect(store.groups(in: .completed).map(\.groupId) == ["g"] && store.groups(in: .inProgress).isEmpty)
    }

    @Test func aStopThatFailedIsTold() async {
        let group = FfiTransferGroup.fake("g", items: [.fake("a")])
        let store = await open(.fake([group]))
        core.answers.stopError = .Http(detail: "https://secret")
        await store.stop(group)
        #expect(store.failure == "The connection to the server failed.")
        core.answers.stopError = nil
        await store.stop(group)
        #expect(store.failure == nil)
    }

    @Test func aNewLookForgetsAnOldFailure() async {
        let group = FfiTransferGroup.fake("g", items: [.fake("a")])
        let store = await open(.fake([group]))
        core.answers.stopError = .Http(detail: "")
        await store.stop(group)
        #expect(store.failure != nil)
        await store.refresh()
        #expect(store.failure == nil)
    }

    @Test func removesWhatTheCoreAllows() async {
        let group = FfiTransferGroup.fake("g", .failed, items: [.fake("a", .failed), .fake("b", .failed)], removable: ["b"])
        let store = await open(.fake([group]))
        await store.remove(group)
        #expect(core.journal.all == ["dismiss b"])
    }

    @Test func clearsHistoryOnly() async {
        let store = await open(.fake([.fake("g", items: [.fake("a")])], history: ["x", "y"]))
        await store.clearHistory()
        #expect(core.journal.all == ["clear x y"])
    }

    @Test func forgetsTheListOfAnotherAccount() async {
        let store = await open(.fake(active: 3))
        core.answers.holdsTransfers = true
        let late = Task { await store.refresh() }
        while core.journal.all.last != "transfers" { await Task.yield() }
        store.close()
        core.answers.holdsTransfers = false
        await late.value
        #expect(store.snapshot == nil && store.badge == 0)
    }

    /// The live connection can be faster than an answer that was asked for before.
    @Test func aNewerListIsNotReplacedByAnOlderOne() async {
        let store = await open(.fake(active: 1))
        core.answers.holdsTransfers = true
        let late = Task { await store.refresh() }
        while core.journal.all.last != "transfers" { await Task.yield() }
        store.received(.fake(active: 7))
        core.answers.holdsTransfers = false
        await late.value
        #expect(store.badge == 7)
    }

    @Test func tellsHowADownloadIsGoing() {
        #expect(transferText(.fake("g", notes: [.downloading(percent: 42), .failedSongs(songs: 1)])) == "Downloading 42% · 1 failed")
        #expect(transferText(.fake("g", notes: [.queued(atSource: true, position: 3)])) == "Queued #3 at source")
        #expect(transferText(.fake("g", notes: [.needAttention(songs: 1)])) == "1 needs attention")
        #expect(transferText(.fake("g", .failed, notes: [.problem(problem: .diskFull)])) == "The server is out of space")
        let time = Date(timeIntervalSince1970: 1_766_320_320).formatted(date: .omitted, time: .shortened)
        let waits: [FfiTransferNote] = [.problem(problem: .notAdded), .triesAgain(at: 1_766_320_320)]
        #expect(transferText(.fake("g", .failed, notes: waits))
            == "Could not be added to your library · Tries again by itself at \(time)")
        #expect(transferText(.fake("g", .completed, ending: .inLibrary)) == "In library")
        #expect(transferText(.fake("g", .needsSource)) == "Choose a source")
        #expect(transferText(.fake("g", .needsMatch)) == "Choose a match")
        var sent = FfiTransferGroup.fake("g", .needsMatch)
        sent.importSent = true
        #expect(transferText(sent) == "Importing…")
    }

    // MARK: Sources and matches

    private var kept: FfiTransferGroup {
        var group = FfiTransferGroup.fake("g", .needsMatch, isAlbum: true, items: [.fake("a", .needsMatch, canCancel: false)])
        group.keptItem = "a"
        group.main = .chooseMatch
        group.menu = [.matchAgain, .currentTags, .details, .discard]
        return group
    }

    private var waiting: FfiTransferGroup {
        var group = FfiTransferGroup.fake("w", .needsSource)
        group.waiting = FfiWaiting(
            jobId: "j1", target: .song(title: "Tide", artist: "Harbor", album: nil, recordingMbid: nil, seconds: nil,
                key: nil, disc: nil, position: nil), nameKey: "k")
        group.main = .pickSource
        group.menu = [.tryAgain, .removeFromList]
        return group
    }

    @Test func offersCurrentTagsOnlyWhenTheMenuDoes() {
        #expect(transferSteps(kept) == [.chooseMatch, .matchAgain, .currentTags])
        var group = kept
        group.menu = []
        #expect(transferSteps(group) == [.chooseMatch])
        // Both open the same page.
        group.main = .editTags
        group.menu = [.chooseMatch, .tryAgain]
        #expect(transferSteps(group) == [.editTags, .tryAgain])
        #expect(transferSteps(waiting) == [.pickSource, .tryAgain, .removeFromList])
        #expect(transferSteps(.fake("g")).isEmpty)
    }

    /// An old list could ask for something twice.
    @Test func heldActionsAreOff() {
        var group = kept
        group.held = [.currentTags]
        #expect(!isHeld(.chooseMatch, in: group) && isHeld(.currentTags, in: group))
        group.importSent = true
        #expect(isHeld(.chooseMatch, in: group))
    }

    @Test func importsWithoutChoosing() async {
        let store = await open(.fake([kept]))
        await store.importKept(kept, as: .asIs)
        #expect(core.journal.all == ["import a \(FfiImportChoice.asIs) nil"] && store.failure == nil)
        core.answers.matchErrors = [.TransferRefused(reason: .movedOn, gone: false)]
        await store.importKept(kept, as: .auto)
        #expect(store.failure == "This download may already be finished, or handled on another device.")
    }

    @Test func takesAWaitingSongOffTheList() async {
        let store = await open(.fake([waiting]))
        await store.dismissWaiting(waiting)
        #expect(core.journal.all == ["dismiss waiting j1"])
    }

    @Test func countsStopAtNine() {
        #expect(countText(0) == nil && countText(9) == "9" && countText(10) == "9+")
    }
}
