import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct AdvancedSettingsTests {
    private func stage(previews: Bool? = false, batch: UInt32 = 5, left: UInt32 = 2, queuePreviews: Bool = false) async throws -> Stage {
        let stage = try await Stage {
            $0.history = previews.map { FfiDiscoveryHistory(server: "", userId: "u1", sessionId: "s", enabled: $0, generation: 1) }
            $0.endlessState = FfiEndlessState(
                settings: FfiEndlessSettings(
                    enabled: true, feel: .adventurous, batchSize: batch, triggerRemaining: left, includeDiscovery: queuePreviews), sync: .current)
        }
        await stage.services.discoveryPlays.load()
        await stage.services.endlessSettings.load()
        return stage
    }

    @Test func everyPageSaysWhatIsChosen() async throws {
        let services = try await stage(batch: 7, left: 3).services
        services.connection.settings.balance = .album
        #expect(services.advancedPages(changedOnly: false) == [.history, .volume, .queue])
        #expect(services.choice(on: .history) == "Discovery previews excluded")
        #expect(services.choice(on: .volume) == Balance.album.name)
        #expect(services.choice(on: .queue) == "Add 7 with 3 left")
    }

    @Test func withoutChangesThereIsNothing() async throws {
        #expect(try await stage().services.advancedPages(changedOnly: true) == [])
    }

    @Test func findsWhatWasChanged() async throws {
        #expect(try await stage(previews: true).services.advancedPages(changedOnly: true) == [.history])
        #expect(try await stage(batch: 6).services.advancedPages(changedOnly: true) == [.queue])
        #expect(try await stage(left: 1).services.advancedPages(changedOnly: true) == [.queue])
        #expect(try await stage(queuePreviews: true).services.advancedPages(changedOnly: true) == [.queue])
        let services = try await stage().services
        services.connection.settings.volumeAdjustment = 1
        #expect(services.advancedPages(changedOnly: true) == [.volume])
        services.connection.settings.restoreVolume()
        services.connection.settings.balance = .off
        #expect(services.advancedPages(changedOnly: true) == [.volume])
    }

    /// An old server does not know the history, and nothing is known before the account has answered.
    @Test func whatIsNotKnownIsNoChange() async throws {
        let old = try await stage(previews: nil).services
        #expect(old.advancedPages(changedOnly: false) == [.volume, .queue])
        let new = try await Stage().services
        new.endlessSettings.close()
        #expect(new.advancedPages(changedOnly: false).contains(.queue) && new.advancedPages(changedOnly: true) == [])
        #expect(new.choice(on: .queue) == SettingsWord.loadingChoice.text)
    }
}
