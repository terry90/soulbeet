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
        #expect(await !mixes.save(new) && mixes.problem != nil && core.answers.sentMixes.isEmpty)
    }

    @Test func fewerDaysWarn() throws {
        var new = try mix()
        new.days -= 1
        #expect(mixes.risks(of: new) == [.fewerDays])
        new.days += 2
        #expect(mixes.risks(of: new).isEmpty)
    }

    @Test func turningOffWarns() throws {
        var new = try mix()
        new.enabled = false
        #expect(mixes.risks(of: new) == [.turnsOff])
        #expect(mixes.risks(of: try mix("balanced")).isEmpty)
    }

    @Test func theLastMixStaysOn() async throws {
        var new = try mix()
        new.enabled = false
        // The second one is on, too.
        #expect(mixes.objection(to: new) == nil)
        #expect(await mixes.save(new))
        var last = try mix("balanced")
        last.enabled = false
        #expect(await !mixes.save(last) && mixes.problem == "To stop all mixes, turn off Discovery Mixes.")
        #expect(core.answers.sentMixes.count == 1)
    }

    @Test func theSwitchSendsOnlyItself() async throws {
        let old = try #require(mixes.known)
        #expect(await mixes.setOn(false))
        let sent = try #require(core.answers.sentMixes.first?.updated)
        #expect(!sent.enabled && sent.mixes == old.mixes && mixes.known?.enabled == false)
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
        #expect(mixes.problem == "Changed on another device. Check it and save again.")
        #expect(try mix("balanced").days == 30 && core.answers.sentMixes.count == 1 && !mixes.isSaving)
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
        #expect(await !mixes.setOn(false))
        #expect(core.answers.sentMixes.isEmpty)
    }

    @Test func anOlderServerHasNone() async {
        core.answers.mixSettings = nil
        await mixes.load()
        #expect(!mixes.isOffered && mixes.known == nil && mixes.problem == nil)
    }

    @Test func textsAreShort() throws {
        var new = try mix()
        (new.trackCount, new.days) = (1, 1)
        #expect(mixText(new) == "1 song · 1 day")
        (new.trackCount, new.days) = (10, 7)
        #expect(mixText(new) == "10 songs · 7 days")
        new.enabled = false
        #expect(mixText(new) == "Off")
    }
}
