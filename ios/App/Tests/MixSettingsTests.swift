import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct MixSettingsTests {
    private let core = FakeCore()
    private let connection = Connection()
    private let mixes: MixSettings

    init() async {
        core.answers.mixSettings = .fake()
        mixes = MixSettings(connection: connection) { [core] in core }
        await mixes.load()
    }

    private func mix(_ profile: String = "conservative") throws -> FfiDiscoveryMix {
        try #require(mixes.known?.mixes.first { $0.profile == profile })
    }

    @Test func sendsTheWholeRecordWithOneMixChanged() async throws {
        let old = try #require(mixes.known)
        var new = try mix()
        new.trackCount = 25
        new.name = "  Easy Finds "
        #expect(await mixes.save(new))
        let sent = try #require(core.answers.sentMixes.first)
        new.name = "Easy Finds"
        #expect(sent.expected == old && sent.updated.mixes == [new] + old.mixes.dropFirst() && core.answers.sentMixes.count == 1)
        #expect(sent.updated.seasonal == old.seasonal && sent.updated.skipLive == old.skipLive && mixes.known == sent.updated)
    }

    @Test(arguments: [(0, 7, "A"), (51, 7, "A"), (10, 0, "A"), (10, 91, "A"), (10, 7, "  "), (10, 7, String(repeating: "a", count: 256))])
    func limitsAreChecked(count: Int, days: Int, name: String) async throws {
        var new = try mix()
        (new.trackCount, new.days, new.name) = (UInt32(count), UInt32(days), name)
        #expect(!mixes.canSave(new))
        #expect(await !mixes.save(new) && core.answers.sentMixes.isEmpty)
    }

    /// Songs that were not kept can then go sooner, also while the mix is off.
    @Test(arguments: ["conservative", "adventurous"]) func fewerDaysWarn(profile: String) throws {
        var new = try mix(profile)
        new.days -= 1
        #expect(mixes.shortens(new))
        new.days += 2
        #expect(!mixes.shortens(new))
    }

    @Test func theLastMixStaysOn() async throws {
        #expect(mixes.last == nil)
        #expect(await mixes.turn(.mix("conservative"), on: false))
        #expect(mixes.last == "balanced")
        #expect(await !mixes.turn(.mix("balanced"), on: false))
        #expect(try mix("balanced").enabled && core.answers.sentMixes.count == 1)
    }

    @Test(arguments: [MixSettings.Part.all, .seasonal, .mix("balanced")], [false, true])
    func aSwitchSendsOnlyItself(part: MixSettings.Part, on: Bool) async throws {
        var old = FfiDiscoveryMixSettings.fake(isOn: !on)
        old.seasonal = !on
        old.mixes[1].enabled = !on
        core.answers.mixSettings = old
        await mixes.load()
        #expect(await mixes.turn(part, on: on))
        switch part {
        case .all: old.enabled = on
        case .seasonal: old.seasonal = on
        case .mix: old.mixes[1].enabled = on
        }
        #expect(core.answers.sentMixes.map(\.updated) == [old] && mixes.known == old)
    }

    @Test func liveRecordingsCanBeSkipped() async throws {
        var new = try #require(mixes.known)
        #expect(await mixes.skipLive(false))
        new.skipLive = false
        #expect(core.answers.sentMixes.map(\.updated) == [new])
    }

    /// The question before turning something off names what goes.
    @Test func saysWhatStops() async throws {
        #expect(mixes.stopped(by: .all) == ["Comfort Zone", "Fresh Mix"])
        #expect(mixes.stopped(by: .mix("balanced")) == ["Fresh Mix"])
        #expect(mixes.stopped(by: .seasonal) == ["Seasonal mixes"])
        core.answers.mixSettings = .fake(isOn: false)
        await mixes.load()
        #expect(mixes.stopped(by: .mix("balanced")) == [])
    }

    /// The switch must not jump back while the server thinks.
    @Test func showsTheChoiceOnItsWay() async throws {
        async let saved = mixes.turn(.seasonal, on: false)
        while !mixes.isSaving { await Task.yield() }
        #expect(mixes.now?.seasonal == false && mixes.known?.seasonal == true)
        #expect(await saved)
    }

    @Test func nothingChangedSendsNothing() async throws {
        #expect(await mixes.save(try mix()))
        #expect(core.answers.sentMixes.isEmpty)
    }

    @Test func aChangeElsewhereIsReadAgain() async throws {
        core.answers.mixError = .ServerHttp(status: 409, body: "")
        core.answers.mixSettings?.mixes[1].days = 30
        var new = try mix()
        new.trackCount = 25
        #expect(await !mixes.save(new))
        #expect(mixes.problem == .mixesFailed)
        #expect(try mix("balanced").days == 30 && core.answers.sentMixes.count == 1 && !mixes.isSaving)
    }

    /// The server has the change, and only its answer got lost.
    @Test func aLostAnswerIsNoProblem() async throws {
        (core.answers.saveError, core.answers.savesAnyway) = (.Http(detail: ""), true)
        var new = try mix()
        new.trackCount = 25
        #expect(await mixes.save(new))
        #expect(try mixes.problem == nil && mix().trackCount == 25 && !mixes.isSaving)
    }

    /// The page then shows both changes, so saving again puts nothing back.
    @Test func aChangeElsewhereJoinsTheOneOnThePage() throws {
        let old = try mix()
        var (mine, theirs) = (old, old)
        (mine.trackCount, mine.name) = (25, "Easy Finds")
        (theirs.days, theirs.name) = (30, "Theirs")
        let both = mine.joining(theirs, since: old)
        #expect(both.trackCount == 25 && both.name == "Easy Finds" && both.days == 30 && both.enabled == old.enabled)
        #expect(old.joining(theirs, since: old) == theirs)
    }

    @Test func aPlaylistThatNeedsRepairIsSaid() async throws {
        core.answers.mixSettings?.playlistRepairNeeded = true
        await mixes.load()
        #expect(mixes.known?.playlistRepairNeeded == true)
    }

    @Test func offlineItCannotBeChanged() async throws {
        #expect(mixes.canChange)
        connection.settings.isOfflineOnly = true
        defer { connection.settings.isOfflineOnly = false }
        #expect(!mixes.canChange)
        #expect(await !mixes.turn(.all, on: false))
        #expect(mixes.note?.word == .mixesOffline)
        #expect(core.answers.sentMixes.isEmpty)
    }

    @Test func anOlderServerHasNone() async {
        core.answers.mixSettings = nil
        await mixes.load()
        #expect(!mixes.isOffered && mixes.known == nil && mixes.note?.word == .updateServer)
    }

    /// A note says what stands in the way, and Refresh asks again.
    @Test func saysWhatIsWrong() async {
        #expect(mixes.note == nil)
        core.answers.mixError = .Http(detail: "")
        #expect(await !mixes.turn(.all, on: false))
        #expect(mixes.note?.word == .mixesFailed && mixes.note?.isProblem == true)
        core.answers.mixSettings?.playlistRepairNeeded = true
        await mixes.load()
        #expect(mixes.problem == nil && mixes.note?.word == .playlistFailed)
        core.answers.mixReadError = .Http(detail: "")
        await mixes.load()
        #expect(mixes.note?.word == .mixesFailed && mixes.known != nil)
        mixes.close()
        #expect(mixes.note?.word == .loadingChoice)
    }

    @Test func textsAreShort() throws {
        var new = try mix()
        (new.trackCount, new.days) = (1, 1)
        #expect(mixText(new) == "1 song · 1 day to decide")
        (new.trackCount, new.days) = (10, 7)
        #expect(mixText(new) == "10 songs · 7 days to decide")
    }

    /// Only the names that the server gives by itself are translated.
    @Test(arguments: [("conservative", "Comfort Zone", "Komfortzone"), ("balanced", "Fresh Picks", "Frische Tipps"),
        ("adventurous", "Deep Cuts", "Geheimtipps"), ("balanced", "Comfort Zone", "Comfort Zone"), ("balanced", "Mine", "Mine")])
    func usualNamesAreTranslated(profile: String, name: String, german: String) throws {
        let mix = FfiDiscoveryMix(profile: profile, enabled: true, name: name, trackCount: 10, days: 7)
        #expect(mix.shownName(in: try Translations.bundle("de")) == german)
    }
}
