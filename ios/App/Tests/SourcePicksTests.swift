import Foundation
import SoulbeetCore
import Testing
@testable import Soulbeet

/// The pages on which the source of a download is chosen.
@MainActor
struct SourcePicksTests {
    private let core = FakeCore()
    private let song = FfiPickTarget.song(title: "Tide", artist: "Harbor", album: nil, recordingMbid: nil, seconds: nil,
        key: nil, disc: nil, position: nil)
    private let album = FfiPickTarget.album(id: "a1", title: "Morning", artist: "Harbor")

    private final class Heard {
        var queued: [FfiPickTarget] = []
        var told: [String] = []
        var transfers = 0
    }
    private let heard = Heard()

    private func makePicks(staysOpen: Bool = false) -> SourcePicks {
        let picks = SourcePicks(staysOpen: staysOpen) { [core] in core }
        picks.onQueued = { [heard] target, _ in heard.queued.append(target) }
        picks.tell = { [heard] in heard.told.append($0) }
        picks.openTransfers = { [heard] in heard.transfers += 1 }
        return picks
    }

    private var pages: [FakePick] { core.answers.picks }
    private let done = FfiPickQueued(queued: 2, alreadyRunning: 0, album: "Morning", services: ["Soulseek"], transfers: ["t1"])
    private let ready = FfiPickBar.choose(songs: 2, services: ["Soulseek"], nameServices: false, folderMissing: false)

    @Test func opensWithWhatWasFound() {
        let picks = makePicks()
        picks.open(song, found: FfiPickFound(searchId: "s1", candidates: []))
        #expect(picks.target == song && picks.view != nil)
        #expect(pages.count == 1 && pages[0].found?.searchId == "s1" && pages[0].target == song)
    }

    @Test func aPressIsAskedOfTheCoreFirst() {
        let picks = makePicks()
        picks.open(album)
        pages[0].shown = .fake(bar: ready)
        pages[0].listener.onChanged()
        pages[0].isLocked = true
        picks.press(.download, heldFor: .milliseconds(80))
        #expect(!pages[0].journal.all.contains("download"))
        pages[0].isLocked = false
        picks.press(.download, heldFor: .milliseconds(80))
        #expect(pages[0].journal.all.contains("download"))
    }

    /// The core is told of every press, also of one that does nothing.
    @Test(arguments: [
        FfiPickBar.choose(songs: 0, services: [], nameServices: false, folderMissing: false),
        .choose(songs: 2, services: [], nameServices: false, folderMissing: true),
    ])
    func aLockedButtonSendsNothing(bar: FfiPickBar) {
        let picks = makePicks()
        picks.open(album)
        pages[0].shown = .fake(bar: bar)
        picks.press(.download, heldFor: .zero)
        #expect(pages[0].journal.all == ["press download"])
    }

    @Test func sendsNothingWithoutTheServer() {
        let picks = makePicks()
        picks.whyHeld = { "Offline Only is on." }
        picks.open(album)
        pages[0].shown = .fake(bar: ready)
        picks.press(.download, heldFor: .zero)
        picks.press(.searchAgain, heldFor: .zero)
        #expect(!pages[0].journal.all.contains("download") && !pages[0].journal.all.contains("search again"))
        picks.press(.viewTransfers, heldFor: .zero)
        #expect(heard.transfers == 1 && picks.view == nil)
    }

    @Test func waitsUntilTheSourceTakesThemAgain() {
        let picks = makePicks()
        picks.open(album)
        pages[0].shown = .fake(bar: .result(result: .fake(.notSent, retry: 2, wait: 5)))
        picks.press(.retry, heldFor: .zero)
        #expect(!pages[0].journal.all.contains("retry"))
        pages[0].shown = .fake(bar: .result(result: .fake(.notSent, retry: 2, otherSource: 1)))
        picks.press(.retry, heldFor: .zero)
        picks.press(.otherSource, heldFor: .zero)
        #expect(pages[0].journal.all.suffix(3) == ["retry", "press otherSource", "other"])
    }

    @Test func comesBackAsItWas() {
        let picks = makePicks()
        picks.open(song)
        picks.hide()
        #expect(picks.view == nil && picks.target == nil && pages[0].journal.all == ["away"])
        picks.open(song, found: FfiPickFound(searchId: "s2", candidates: []))
        #expect(pages.count == 1 && pages[0].journal.all == ["away", "again s2"] && picks.target == song)
    }

    /// Only a page with songs that are not settled must be kept for another one.
    @Test(arguments: [true, false])
    func keepsWhatIsUnderWay(hasOpenSongs: Bool) {
        let picks = makePicks()
        picks.open(song)
        pages[0].shown = .fake(hasOpenSongs: hasOpenSongs)
        picks.open(album)
        #expect(picks.target == album)
        picks.open(song)
        #expect(pages.count == (hasOpenSongs ? 2 : 3))
    }

    @Test func closesWhenEverythingIsQueued() async throws {
        let picks = makePicks()
        picks.open(album)
        pages[0].listener.onAnswered(queued: done)
        try await eventually { picks.view == nil }
        #expect(heard.queued == [album] && heard.told == ["Queued “Morning” (2 tracks) for download."])
        picks.open(album)
        #expect(pages.count == 2)
    }

    @Test func directSearchStaysOpen() async throws {
        let picks = makePicks(staysOpen: true)
        let words = FfiPickTarget.words(text: "tide", scope: .folders, services: ["slskd"])
        picks.open(words)
        pages[0].listener.onAnswered(queued: done)
        try await eventually { !heard.told.isEmpty }
        #expect(picks.view != nil && heard.queued == [words])
        // The same words are searched for once more.
        picks.open(words)
        #expect(pages.count == 2)
    }

    @Test func saysWhatIsMissingWhenOutOfSight() async throws {
        let picks = makePicks()
        picks.open(album)
        pages[0].shown = .fake(bar: .result(result: .fake(.needsSource, queued: 3, songs: 1)))
        pages[0].listener.onAnswered(queued: nil)
        try await eventually { if case .result = picks.view?.bar { true } else { false } }
        #expect(heard.told.isEmpty)
        picks.hide()
        pages[0].listener.onAnswered(queued: nil)
        try await eventually { !heard.told.isEmpty }
        #expect(heard.told == ["3 queued, 1 needs a source."] && picks.view == nil)
    }

    @Test func knowsWhetherItIsSeen() {
        let picks = makePicks()
        picks.setSeen(true)
        picks.open(album)
        picks.setSeen(false)
        picks.setSeen(true)
        #expect(pages[0].journal.all == ["away", "seen"])
    }

    @Test func lateNewsOfAClosedPageIsIgnored() async throws {
        let picks = makePicks()
        picks.open(album)
        let page = pages[0]
        picks.close()
        #expect(picks.view == nil)
        page.listener.onChanged()
        page.listener.onAnswered(queued: done)
        try await Task.sleep(for: .milliseconds(50))
        #expect(picks.view == nil && heard.queued.isEmpty && heard.told.isEmpty)
        // Another account starts anew.
        picks.open(album)
        #expect(pages.count == 2)
    }
}
