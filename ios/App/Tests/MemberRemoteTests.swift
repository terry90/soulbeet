import Foundation
import SoulbeetCore
import Synchronization
import Testing

@testable import Soulbeet

final class FakeMemberCore: MemberRemoteCore {
    struct State: Sendable {
        var access = FfiMemberAccess(revision: "1", grants: [])
        var players: [FfiMemberPlayer] = []
        var error: FfiError?
        var readCount = 0
        var holdsPlayers = false
        var edits: [String] = []
        var commands: [FfiMemberAction] = []
    }

    let state = Mutex(State())

    func memberAccess() async throws -> FfiMemberAccess {
        state.withLock { $0.readCount += 1 }
        if let error = state.withLock({ $0.error }) { throw error }
        return state.withLock { $0.access }
    }

    func grantMember(revision: String, deviceId: String, username: String) async throws -> FfiMemberAccess {
        state.withLock { $0.edits.append(revision) }
        guard revision == state.withLock({ $0.access.revision }) else { throw FfiError.ServerHttp(status: 409, body: "") }
        return state.withLock {
            let grant = FfiMemberGrant(grantId: "new", deviceId: deviceId, deviceName: "TV", username: username)
            $0.access = FfiMemberAccess(revision: "2", grants: [grant])
            return $0.access
        }
    }

    func revokeMember(revision: String, grantId: String) async throws -> FfiMemberAccess {
        state.withLock {
            $0.edits.append(revision)
            $0.access = FfiMemberAccess(revision: "3", grants: $0.access.grants.filter { $0.grantId != grantId })
            return $0.access
        }
    }

    func memberPlayers() async throws -> [FfiMemberPlayer] {
        let players = state.withLock {
            $0.readCount += 1
            return $0.players
        }
        while state.withLock({ $0.holdsPlayers }) { try await Task.sleep(for: .milliseconds(5)) }
        if let error = state.withLock({ $0.error }) { throw error }
        return players
    }

    func controlMember(grantId: String, session: String, action: FfiMemberAction) async throws {
        state.withLock { $0.commands.append(action) }
        if let error = state.withLock({ $0.error }) { throw error }
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct MemberRemoteTests {
    private let core = FakeMemberCore()
    private let panel = MemberRemote(interval: .milliseconds(20))
    private let tv = FfiMemberPlayer(
        grantId: "a", session: "one", owner: "Alex", deviceName: "TV", title: "Song", artist: "Band",
        playing: true, positionMs: 2000, durationMs: 60000, volume: 0.4)

    private func eventually(_ condition: () -> Bool) async throws {
        for _ in 0..<200 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        try #require(condition())
    }

    @Test func onlyMemberCommandsExpireOnTheWayToThePlayer() {
        let received = ContinuousClock.now
        let member = FfiConnectEvent.memberCommand(
            command: FfiMemberCommand(songId: "a", queueIndex: 0, playing: true, action: .pause))
        let owner = FfiConnectEvent.command(fromDeviceId: "tv", command: .pause)
        #expect(member.canDeliver(received: received, now: received + .seconds(2)))
        #expect(!member.canDeliver(received: received, now: received + .milliseconds(2001)))
        #expect(owner.canDeliver(received: received, now: received + .seconds(10)))
    }

    @Test func grantsUseFreshRevisionAndNeverReplayAStaleSave() async throws {
        let visit = Task { await panel.observe { core } }
        defer { visit.cancel() }
        try await eventually { panel.access != nil }
        core.state.withLock { $0.access.revision = "other" }
        #expect(await !panel.grant(deviceID: "tv", username: "Sam"))
        #expect(panel.failed && panel.access?.revision == "other")
        #expect(core.state.withLock { $0.edits } == ["1"])
        #expect(await panel.grant(deviceID: "tv", username: "  Sam  "))
        let grant = try #require(panel.access?.grants.first)
        #expect(grant.username == "Sam" && grant.deviceId == "tv")
        panel.revoke(grant)
        try await eventually { !panel.busy }
        #expect(panel.access?.grants.isEmpty == true)
        #expect(core.state.withLock { $0.edits } == ["1", "other", "2"])
    }

    @Test func ignoresAnOldDragAndDropsThePlayerOnRevocation() async throws {
        core.state.withLock { $0.players = [tv] }
        let visit = Task { await panel.observe { core } }
        defer { visit.cancel() }
        try await eventually { panel.players == [tv] }
        core.state.withLock { $0.players[0].session = "two" }
        try await eventually { panel.players.first?.session == "two" }
        panel.control(tv, .seek(positionMs: 10_000))
        let current = try #require(panel.players.first)
        panel.control(current, .pause)
        try await eventually { !panel.busy }
        core.state.withLock { $0.players = [] }
        try await eventually { panel.players.isEmpty }
        panel.control(current, .next)
        #expect(!panel.busy && core.state.withLock { $0.commands } == [.pause])
    }

    @Test func aPressWaitsForANewSnapshotBeforeAnotherCommand() async throws {
        let panel = MemberRemote(interval: .seconds(30))
        core.state.withLock { $0.players = [tv] }
        let visit = Task { await panel.observe { core } }
        defer { visit.cancel() }
        try await eventually { panel.players == [tv] }
        core.state.withLock {
            $0.players[0].session = "two"
            $0.holdsPlayers = true
        }
        panel.control(tv, .next)
        try await eventually { core.state.withLock { $0.readCount } == 3 }
        #expect(panel.busy)
        panel.control(tv, .pause)
        core.state.withLock { $0.holdsPlayers = false }
        try await eventually { !panel.busy }
        #expect(panel.players.first?.session == "two")
        #expect(core.state.withLock { $0.commands } == [.next])
    }

    @Test func betweenSongsOnlyTheSelectedGrantSurvives() async throws {
        core.state.withLock { $0.players = [tv] }
        let visit = Task { await panel.observe { core } }
        defer { visit.cancel() }
        try await eventually { panel.players == [tv] }
        panel.select(tv)
        core.state.withLock { $0.players = [] }
        try await eventually { panel.players.isEmpty }
        panel.control(tv, .next)
        #expect(core.state.withLock { $0.commands.isEmpty })
        #expect(panel.selected == tv.grantId)
        var next = tv
        next.session = "next"
        next.title = "New song"
        core.state.withLock { $0.players = [next] }
        try await eventually { panel.players == [next] }
        #expect(panel.selected == tv.grantId)
        panel.close()
        #expect(panel.selected == nil)
    }

    @Test func aMissingGrantExpiresEvenWhilePollsContinue() async throws {
        let panel = MemberRemote(interval: .milliseconds(20), selectionGrace: .milliseconds(150))
        core.state.withLock { $0.players = [tv] }
        let visit = Task { await panel.observe { core } }
        defer { visit.cancel() }
        try await eventually { panel.players == [tv] }
        panel.select(tv)
        core.state.withLock { $0.players = [] }
        try await eventually { panel.players.isEmpty }
        #expect(panel.selected == tv.grantId)
        try await eventually { panel.selected == nil }
        core.state.withLock { $0.players = [tv] }
        try await eventually { panel.players == [tv] }
        #expect(panel.selected == nil)
    }

    @Test func aFailedReadClearsTheSelectionDuringASongChange() async throws {
        core.state.withLock { $0.players = [tv] }
        let visit = Task { await panel.observe { core } }
        defer { visit.cancel() }
        try await eventually { panel.players == [tv] }
        panel.select(tv)
        core.state.withLock { $0.players = [] }
        try await eventually { panel.players.isEmpty }
        #expect(panel.selected == tv.grantId)
        core.state.withLock { $0.error = .ServerHttp(status: 500, body: "") }
        try await eventually { panel.unavailable }
        #expect(panel.selected == nil && panel.players.isEmpty)
    }

    @Test func networkFailureDoesNotRepeatSkipOrKeepMetadata() async throws {
        core.state.withLock { $0.players = [tv] }
        let visit = Task { await panel.observe { core } }
        defer { visit.cancel() }
        try await eventually { !panel.players.isEmpty }
        panel.select(tv)
        core.state.withLock { $0.error = .ServerHttp(status: 500, body: "") }
        panel.control(tv, .next)
        panel.control(tv, .next)
        try await eventually { panel.unavailable && !panel.busy }
        #expect(panel.players.isEmpty && panel.selected == nil)
        core.state.withLock { $0.error = nil }
        panel.retry()
        try await eventually { !panel.unavailable }
        #expect(core.state.withLock { $0.commands } == [.next])
        panel.close()
        #expect(panel.access == nil && panel.players.isEmpty)
    }

    @Test func aLateResponseCannotReopenAClosedPanelOrReachAnotherAccount() async throws {
        core.state.withLock {
            $0.players = [tv]
            $0.holdsPlayers = true
        }
        let first = Task { await panel.observe { core } }
        defer { first.cancel() }
        try await eventually { core.state.withLock { $0.readCount } == 2 }
        try await Task.sleep(for: .milliseconds(60))
        #expect(core.state.withLock { $0.readCount } == 2)
        panel.close()
        let other = FakeMemberCore()
        let second = Task { await panel.observe { other } }
        defer { second.cancel() }
        try await eventually { other.state.withLock { $0.readCount } >= 2 }
        core.state.withLock { $0.holdsPlayers = false }
        await first.value
        #expect(panel.access != nil && panel.players.isEmpty)
        panel.control(tv, .play)
        #expect(!panel.busy)
    }

    @Test func oldServersDoNotShowADeadRemote() async {
        core.state.withLock { $0.error = .ServerHttp(status: 404, body: "") }
        await panel.observe { core }
        #expect(core.state.withLock { $0.readCount } == 1)
        #expect(!panel.unavailable && panel.access == nil && panel.players.isEmpty)
    }
}
