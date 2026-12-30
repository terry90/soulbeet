import Foundation
import SoulbeetCore
import Testing
@testable import Soulbeet

/// Search in the download services, without the catalog.
@MainActor
struct DirectSearchTests {
    private let core = FakeCore()
    private let direct: DirectSearch

    init() {
        core.answers.directServices = .success([
            FfiDirectService(id: "slskd", name: "Soulseek", isSlow: false), FfiDirectService(id: "dc", name: "Direct Connect", isSlow: true),
        ])
        direct = DirectSearch { [core] in core }
    }

    private var searches: [FfiPickTarget] { core.answers.picks.map(\.target) }

    private func search(_ words: String) {
        direct.words = words
        direct.search()
    }

    @Test func asksOnlyTickedServices() async {
        await direct.lookForServices()
        #expect(direct.services?.map(\.name) == ["Soulseek", "Direct Connect"])
        direct.unticked = ["dc"]
        direct.scope = .files
        search("  tide ")
        #expect(searches == [.words(text: "tide", scope: .files, services: ["slskd"])])
        #expect(direct.picks.view != nil)
    }

    @Test func noneTickedSaysSo() async {
        await direct.lookForServices()
        direct.unticked = ["dc", "slskd"]
        search("tide")
        #expect(direct.hasNoneTicked && searches.isEmpty)
        direct.unticked = ["dc"]
        #expect(!direct.hasNoneTicked)
    }

    @Test func theSameSearchIsNotAskedTwice() async throws {
        await direct.lookForServices()
        search("tide")
        let page = try #require(core.answers.picks.first)
        page.shown = .fake(searching: true, hasOpenSongs: false)
        page.listener.onChanged()
        try await eventually { direct.picks.view?.searching == true }
        search("tide")
        #expect(searches.count == 1)
        search("harbor")
        #expect(searches.count == 2)
        // It is over, so there may be more now.
        search("harbor")
        #expect(searches.count == 3)
    }

    @Test func emptyWordsTakeTheResultsAway() {
        search("tide")
        search("  ")
        #expect(direct.picks.view == nil && searches.count == 1)
    }

    /// Only a press asks a source.
    @Test func openingTakesTheWordsAlongAndAsksNothing() async {
        #expect(!direct.isOpen)
        direct.open(with: "tide", tab: .tracks)
        await direct.lookForServices()
        #expect(direct.isOpen && direct.words == "tide" && direct.scope == .files)
        direct.words = "tide flac"
        direct.scope = .folders
        direct.unticked = ["dc"]
        #expect(searches.isEmpty)
        direct.search()
        #expect(searches == [.words(text: "tide flac", scope: .folders, services: ["slskd"])])
    }

    @Test(arguments: [(SearchTab.tracks, FfiDirectScope.files), (.albums, .folders), (.all, .files), (.artists, .files)])
    func looksForWhatTheFilterShows(tab: SearchTab, scope: FfiDirectScope) {
        direct.scope = tab == .tracks ? .folders : .files
        direct.open(with: "tide", tab: tab)
        #expect(direct.scope == scope)
    }

    @Test func whatWasFoundStaysForTheSameWords() {
        direct.open(with: "tide", tab: .all)
        direct.search()
        direct.leave()
        #expect(!direct.isOpen)
        direct.open(with: "tide", tab: .all)
        #expect(direct.picks.view != nil && searches.count == 1)
        direct.leave()
        // Without words for the music, those from here are still good.
        direct.open(with: " ", tab: .all)
        #expect(direct.words == "tide" && direct.picks.view != nil)
        direct.open(with: "harbor", tab: .all)
        #expect(direct.words == "harbor" && direct.picks.view == nil && searches.count == 1)
    }

    @Test func whatWasChangedHereIsStillThereAfterALookAtTheMusic() {
        direct.open(with: "tide", tab: .albums)
        direct.words = "tide flac"
        direct.scope = .files
        direct.search()
        for (words, tab) in [("tide", SearchTab.albums), ("", .all)] {
            direct.leave()
            direct.open(with: words, tab: tab)
            #expect(direct.words == "tide flac" && direct.scope == .files && direct.picks.view != nil)
        }
        direct.open(with: "harbor", tab: .albums)
        #expect(direct.words == "harbor" && direct.scope == .folders && direct.picks.view == nil)
    }

    @Test func anotherAccountStartsWithMusic() async {
        await direct.lookForServices()
        direct.open(with: "tide", tab: .tracks)
        direct.unticked = ["dc"]
        direct.search()
        direct.close()
        #expect(!direct.isOpen && direct.words.isEmpty && direct.services == nil && direct.picks.view == nil)
        #expect(direct.scope == .files && direct.unticked == ["dc"])
    }

    @Test func asksNothingWhileItIsHeld() async {
        direct.picks.whyHeld = { "Offline Only is on. Turn it off first." }
        direct.open(with: "tide", tab: .all)
        await direct.lookForServices()
        direct.search()
        #expect(core.journal.all.isEmpty && searches.isEmpty && !direct.isSettled)
    }

    @Test func asksNothingWithoutASource() async {
        core.answers.directServices = .success([])
        #expect(!direct.hasNoServices)
        await direct.lookForServices()
        search("tide")
        #expect(direct.hasNoServices && searches.isEmpty)
    }

    /// The core asks for them by itself.
    @Test func searchesWithoutKnowingTheServices() async {
        core.answers.directServices = .failure(FfiError.ServerHttp(status: 500, body: ""))
        await direct.lookForServices()
        #expect(direct.services == nil && direct.isSettled)
        search("tide")
        #expect(searches == [.words(text: "tide", scope: .folders, services: [])])
    }

    /// They change while the app is open, and stay when the server does not answer.
    @Test func keepsTheServicesItKnows() async {
        await direct.lookForServices()
        core.answers.directServices = .failure(FfiError.ServerHttp(status: 500, body: ""))
        await direct.lookForServices()
        #expect(direct.services?.count == 2)
    }
}
