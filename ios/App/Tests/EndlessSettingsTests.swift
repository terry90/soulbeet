import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct EndlessSettingsTests {
    private let core = FakeCore()
    private let settings: EndlessSettings
    private let account = FfiEndlessSettings(
        enabled: true, feel: .balanced, batchSize: 5, triggerRemaining: 2, includeDiscovery: false)

    init() {
        settings = EndlessSettings { [core] in core }
        core.answers.endlessState = FfiEndlessState(settings: account, sync: .current)
    }

    private var asked: [FakeCore.EndlessChange] { core.answers.endlessChanges }

    /// Nothing is added before the account is known.
    @Test func readsWhatTheAccountSays() async {
        #expect(!settings.now.enabled && !settings.isKnown)
        await settings.load()
        #expect(settings.now == account && settings.isKnown && settings.state == .current)
        #expect(asked == [.init(edit: nil, replay: false, useLocal: nil)])
    }

    @Test func aChangeShowsAtOnce() async {
        await settings.load()
        let sent = settings.change { $0.feel = .adventurous }
        #expect(settings.now.feel == .adventurous)
        await sent.value
        #expect(asked.last?.edit?.feel == .adventurous && asked.last?.edit?.batchSize == 5 && settings.state == .current)
        await settings.change { $0.feel = .adventurous }.value
        #expect(asked.count == 2)
    }

    @Test func twoQuickChangesBothCount() async {
        await settings.load()
        let first = settings.change { $0.batchSize = 9 }
        let second = settings.change { $0.triggerRemaining = 4 }
        await first.value
        await second.value
        #expect(settings.now.batchSize == 9 && settings.now.triggerRemaining == 4)
        #expect(core.answers.endlessState.settings == settings.now)
    }

    @Test func offlineTheChangeWaits() async {
        await settings.load()
        core.answers.endlessState.sync = .offline
        await settings.change { $0.enabled = false }.value
        #expect(!settings.now.enabled && settings.state == .offline && !settings.isNotSaved)
        core.answers.endlessState.sync = .current
        await settings.load(replay: true)
        #expect(asked.last == .init(edit: nil, replay: true, useLocal: nil) && settings.state == .current)
    }

    @Test func aRefusedChangeGoesBack() async {
        await settings.load()
        core.answers.endlessError = .Http(detail: "")
        await settings.change { $0.enabled = false }.value
        #expect(settings.now == account && settings.isNotSaved)
        core.answers.endlessError = nil
        await settings.change { $0.enabled = false }.value
        #expect(!settings.now.enabled && !settings.isNotSaved)
    }

    @Test(arguments: [true, false]) func aConflictAsks(keepsMine: Bool) async {
        await settings.load()
        core.answers.endlessState.sync = .conflict
        await settings.change { $0.batchSize = 9 }.value
        #expect(settings.state == .conflict)
        core.answers.endlessState.sync = .current
        await settings.settle(keepsMine: keepsMine)
        #expect(asked.last == .init(edit: nil, replay: false, useLocal: keepsMine) && settings.state == .current)
    }

    @Test func aServerThatKnowsNothingLeavesItOff() async {
        core.answers.endlessState.sync = .unavailable
        await settings.load()
        #expect(!settings.isKnown && !settings.now.enabled)
        await settings.change { $0.enabled = true }.value
        #expect(!settings.now.enabled && asked.count == 1)
    }

    @Test func aNewAccountStartsFresh() async {
        await settings.load()
        let late = settings.change { $0.batchSize = 9 }
        settings.close()
        await late.value
        #expect(!settings.isKnown && !settings.now.enabled && settings.state == .loading)
    }
}
