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

    @Test func asksOnlyTickedServices() async {
        await direct.lookForServices()
        #expect(direct.services?.map(\.name) == ["Soulseek", "Direct Connect"])
        direct.unticked = ["dc"]
        direct.scope = .files
        direct.search("  tide ")
        #expect(searches == [.words(text: "tide", scope: .files, services: ["slskd"])])
        #expect(direct.picks.view != nil)
    }

    @Test func noneTickedSaysSo() async {
        await direct.lookForServices()
        direct.unticked = ["dc", "slskd"]
        direct.search("tide")
        #expect(direct.hasNoneTicked && searches.isEmpty)
        direct.unticked = ["dc"]
        #expect(!direct.hasNoneTicked)
    }

    @Test func theSameSearchIsNotAskedTwice() async throws {
        await direct.lookForServices()
        direct.search("tide")
        let page = try #require(core.answers.picks.first)
        page.shown = .fake(searching: true, hasOpenSongs: false)
        page.listener.onChanged()
        try await eventually { direct.picks.view?.searching == true }
        direct.search("tide")
        #expect(searches.count == 1)
        direct.search("harbor")
        #expect(searches.count == 2)
        // It is over, so there may be more now.
        direct.search("harbor")
        #expect(searches.count == 3)
    }

    @Test func emptyWordsTakeTheResultsAway() {
        direct.search("tide")
        direct.search("  ")
        #expect(direct.picks.view == nil && searches.count == 1)
    }

    @Test func keepsScopeAndServicesWhenOpenedAgain() async {
        await direct.lookForServices()
        direct.scope = .files
        direct.unticked = ["dc"]
        direct.search("tide")
        direct.open()
        #expect(direct.picks.view == nil && direct.scope == .files && direct.unticked == ["dc"])
        direct.close()
        #expect(direct.services == nil && direct.scope == .files && direct.unticked == ["dc"])
    }

    /// The core asks for them by itself.
    @Test func searchesWithoutKnowingTheServices() async {
        core.answers.directServices = .failure(FfiError.ServerHttp(status: 500, body: ""))
        await direct.lookForServices()
        #expect(direct.services == nil && direct.isSettled)
        direct.search("tide")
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
