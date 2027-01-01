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

    /// The second one starts from the first, which the account never had.
    @Test func twoRefusedChangesBothGoBack() async {
        await settings.load()
        core.answers.endlessError = .Http(detail: "")
        let first = settings.change { $0.batchSize = 9 }
        let second = settings.change { $0.triggerRemaining = 4 }
        await first.value
        await second.value
        #expect(settings.now == account && settings.isNotSaved)
    }

    @Test func aRefusedChangeKeepsTheOneBefore() async {
        await settings.load()
        let first = settings.change { $0.batchSize = 9 }
        while asked.count < 2 { await Task.yield() }
        core.answers.endlessError = .Http(detail: "")
        let second = settings.change { $0.triggerRemaining = 4 }
        await first.value
        await second.value
        #expect(settings.now.batchSize == 9 && settings.now.triggerRemaining == 2 && settings.isNotSaved)
    }

    @Test func theTimingCanBeRestored() async {
        core.answers.endlessState.settings.includeDiscovery = true
        await settings.load()
        #expect(settings.hasUsualTiming)
        await settings.change { ($0.batchSize, $0.triggerRemaining) = (9, 4) }.value
        #expect(!settings.hasUsualTiming)
        await settings.restoreTiming().value
        // What is added is another choice.
        #expect(settings.now.batchSize == 5 && settings.now.triggerRemaining == 2 && settings.now.includeDiscovery && settings.hasUsualTiming)
        #expect(asked.last?.edit?.batchSize == 5)
    }

    @Test func saysThatItLoads() async {
        #expect(settings.isLoading)
        await settings.load()
        #expect(!settings.isLoading)
        settings.close()
        core.answers.endlessState.sync = .unavailable
        await settings.load()
        #expect(!settings.isLoading && settings.isMissing)
    }

    /// Only what went wrong is red and can be tried again. A conflict waits for an answer first.
    @Test(arguments: [
        (FfiEndlessSync.conflict, SettingsWord.queueConflict, false, false, false), (.offline, .queueOffline, false, false, true),
        (.failed, .queueFailed, true, true, true),
    ])
    func saysWhatIsTheMatter(state: FfiEndlessSync, word: SettingsWord, isProblem: Bool, canRetry: Bool, canChange: Bool) async {
        await settings.load()
        #expect(settings.note == nil && settings.canChange && !settings.canRetry)
        core.answers.endlessState.sync = state
        await settings.load()
        #expect(settings.note?.word == word && settings.note?.isProblem == isProblem)
        #expect(settings.canRetry == canRetry && settings.canChange == canChange)
    }

    @Test func anUnknownAccountCanBeAskedAgain() async {
        core.answers.endlessState.sync = .unavailable
        await settings.load()
        #expect(settings.note?.word == .queueUnavailable && settings.canRetry && !settings.canChange)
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
