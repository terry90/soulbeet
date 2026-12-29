import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct DiscoverySongsTests {
    private let now = Date(timeIntervalSince1970: 1_798_200_000)  // 2026-12-25 12:00 UTC

    @Test(arguments: [
        ("2027-01-01T12:00:00Z", 7), ("2027-01-01T12:00:00.123456+00:00", 7), ("2027-01-01 12:00:00", 7),
        ("2026-12-25T18:00:00Z", 0), ("2026-12-20T12:00:00Z", 0), ("2026-12-27", 1), ("2026-12-27T01:00:00+02:00", 1),
        ("soon", nil), (nil, nil),
    ] as [(String?, Int?)])
    func countsTheDaysLeft(text: String?, days: Int?) throws {
        let pick = try #require(picks([.fake("p", song: "a", expires: text)])["a"])
        #expect(daysLeft(pick, now: now) == days)
    }

    @Test func onlyPendingSongsThatAreHere() {
        let found = picks([
            .fake("p1", song: "a"), .fake("p2", song: nil), .fake("p3", song: "c", status: "promoted"),
        ])
        #expect(found == ["a": Pick(id: "p1", expires: nil)])
    }

    @Test(arguments: [(0, "Last day"), (1, "1 day left"), (5, "5 days left")])
    func saysHowLong(days: Int, text: String) { #expect(daysText(days) == text) }
}
