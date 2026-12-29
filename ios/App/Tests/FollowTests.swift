import Testing

@testable import Soulbeet

@MainActor
struct FollowTests {
    @Test func reportsEveryChangeOnce() async throws {
        let connection = Connection()
        var seen: [Bool] = []
        follow({ [weak connection] in connection?.isOnline }) { seen.append($0) }
        for isOnline in [false, false, true] {
            connection.update(isOnline: isOnline, isLimited: false)
            try await Task.sleep(for: .milliseconds(20))
        }
        connection.update(isOnline: true, isLimited: true)
        try await Task.sleep(for: .milliseconds(20))
        #expect(seen == [false, true])
    }
}
