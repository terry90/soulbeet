import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
struct DiscoveryPlaysTests {
    private let core = FakeCore()
    private let plays: DiscoveryPlays
    private let off = FfiDiscoveryHistory(
        server: "https://example.com", userId: "u1", sessionId: "s", enabled: false, generation: 3)

    init() { plays = DiscoveryPlays { [core] in core } }

    @Test func readsWhatTheServerSays() async {
        core.answers.history = off
        #expect(plays.isOn == nil)
        await plays.load()
        #expect(plays.isOn == false && core.journal.all == ["ask history"])
    }

    @Test func savesForTheAccount() async throws {
        core.answers.history = off
        await plays.load()
        try await plays.set(true)
        #expect(plays.isOn == true && core.journal.all.last == "count discovery true")
    }

    /// The switch must show what the server really does.
    @Test func goesBackWhenSavingFails() async {
        core.answers.history = off
        await plays.load()
        core.answers.historyError = .Http(detail: "")
        await #expect(throws: FfiError.Http(detail: "")) { try await plays.set(true) }
        #expect(plays.isOn == false && !plays.isSaving)
    }

    @Test func changesNothingBeforeItKnows() async throws {
        try await plays.set(true)
        #expect(plays.isOn == nil && core.journal.all.isEmpty)
    }
}
