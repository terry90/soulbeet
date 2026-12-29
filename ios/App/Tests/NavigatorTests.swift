import Testing

@testable import Soulbeet

@MainActor
struct NavigatorTests {
    @Test func searchStandsApartInLiquidGlass() {
        #expect(Navigator.Area.order(in: .glass) == [.home, .discover, .library, .activity, .search])
        #expect(Navigator.Area.order(in: .classic) == [.home, .discover, .search, .library, .activity])
    }

    @Test func everyTabIsInBothLooks() {
        for look in Look.allCases { #expect(Set(Navigator.Area.order(in: look)) == Set(Navigator.Area.allCases)) }
    }

    @Test func theOpenTabGoesBackToItsFirstPage() {
        let navigator = Navigator()
        navigator.select(.library)
        navigator.open(.section(.albums))
        navigator.select(.home)
        navigator.select(.library)
        #expect(navigator.path(of: .library) == [.section(.albums)])
        navigator.select(.library)
        #expect(navigator.path(of: .library).isEmpty && navigator.area == .library)
    }

    /// The number on the tab must not lead to an empty page.
    @Test(arguments: [
        (ActivitySection.transfers, 3, 0, ActivitySection.downloads), (.downloads, 0, 2, .transfers), (.transfers, 3, 2, .transfers),
        (.downloads, 3, 2, .downloads), (.downloads, 0, 0, .downloads), (.history, 3, 2, .history),
    ])
    func activityOpensWhereSomethingHappens(before: ActivitySection, phone: Int, server: Int, after: ActivitySection) {
        let navigator = Navigator()
        navigator.activity = before
        navigator.activityCounts = { (phone, server) }
        navigator.select(.activity)
        #expect(navigator.activity == after)
    }

    @Test func aSectionTheUserChoseStaysOpen() {
        let navigator = Navigator()
        navigator.activityCounts = { (3, 0) }
        navigator.select(.activity)
        navigator.activity = .transfers
        navigator.select(.activity)
        #expect(navigator.activity == .transfers)
    }

    @Test func askingForTransfersShowsThem() {
        let navigator = Navigator()
        navigator.activity = .history
        navigator.activityCounts = { (3, 0) }
        navigator.showTransfers()
        #expect(navigator.area == .activity && navigator.activity == .transfers)
    }
}
