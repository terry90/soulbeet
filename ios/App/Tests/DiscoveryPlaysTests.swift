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
        #expect(plays.isOn == false && !plays.isSaving && plays.note(isOnline: true)?.word == .historyFailed)
        await plays.load()
        #expect(plays.note(isOnline: true) == nil)
    }

    /// The row on the page before says the same in short.
    @Test func saysHowItStands() async throws {
        #expect(plays.summary(isOnline: true) == .loadingChoice && plays.summary(isOnline: false) == .historyOffline)
        await plays.load()
        #expect(plays.summary(isOnline: true) == .updateServer && plays.note(isOnline: true)?.word == .updateServer)
        core.answers.history = off
        await plays.load()
        #expect(plays.summary(isOnline: true) == .previewsExcluded && plays.note(isOnline: true) == nil)
        #expect(plays.summary(isOnline: false) == .previewsExcluded && plays.note(isOnline: false)?.word == .historyOffline)
        try await plays.set(true)
        #expect(plays.summary(isOnline: true) == .previewsIncluded)
        core.answers.historyReadError = .Http(detail: "")
        await plays.load()
        #expect(plays.summary(isOnline: true) == .historyFailed && plays.note(isOnline: true)?.isProblem == true)
        #expect(plays.canRetry)
    }

    @Test func forgetsTheAccount() async {
        core.answers.history = off
        await plays.load()
        plays.close()
        #expect(plays.isOn == nil && plays.summary(isOnline: true) == .loadingChoice)
    }

    @Test func changesNothingBeforeItKnows() async throws {
        try await plays.set(true)
        #expect(plays.isOn == nil && core.journal.all.isEmpty)
    }
}
