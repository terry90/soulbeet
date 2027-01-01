import Foundation
import Observation
import SoulbeetCore

/// How Endless adds songs. It belongs to the account. The core keeps a copy and the changes that wait for a connection.
@MainActor
@Observable
final class EndlessSettings {
    /// Off until the account is known.
    nonisolated static let unknown = FfiEndlessSettings(
        enabled: false, feel: .balanced, batchSize: 0, triggerRemaining: 0, includeDiscovery: false)

    private(set) var now = unknown
    private(set) var state = FfiEndlessSync.loading
    /// The last change was refused, and the old choice is back.
    private(set) var isNotSaved = false
    var isKnown: Bool { now != Self.unknown }
    /// How much is added, when and from what, as at first. Every app has the same numbers.
    var hasUsualQueue: Bool { hasUsualTiming && !now.includeDiscovery }
    var hasUsualTiming: Bool { now.batchSize == Self.usualBatch && now.triggerRemaining == Self.usualRemaining }
    nonisolated static let usualBatch: UInt32 = 5
    nonisolated static let usualRemaining: UInt32 = 2

    /// Nobody knows yet what the account has.
    var isLoading: Bool { !isKnown && state == .loading }

    /// Only the answer to the latest question counts.
    @ObservationIgnored private var turn = 0
    /// What the core said last. A refused change goes back to it, also when the one before was refused too.
    @ObservationIgnored private var confirmed = unknown
    /// Goes up when the account changes.
    @ObservationIgnored private var round = 0
    @ObservationIgnored private var running: Task<Void, Never>?
    @ObservationIgnored private let core: () -> (any SessionCore)?

    init(core: @escaping () -> (any SessionCore)?) { self.core = core }

    /// With `replay`, changes that waited for a connection go out too.
    func load(replay: Bool = false) async { await sync(before: now, replay: replay).value }

    @discardableResult
    func change(_ edit: (inout FfiEndlessSettings) -> Void) -> Task<Void, Never> {
        let before = now
        var new = now
        edit(&new)
        guard isKnown, new != before else { return Task {} }
        now = new
        isNotSaved = false
        return sync(before: before, edit: new)
    }

    /// How much is added and when. From what stays as it is.
    @discardableResult
    func restoreTiming() -> Task<Void, Never> {
        change { ($0.batchSize, $0.triggerRemaining) = (Self.usualBatch, Self.usualRemaining) }
    }

    /// After a change here and another one elsewhere.
    func settle(keepsMine: Bool) async { await sync(before: now, useLocal: keepsMine).value }

    /// Call when the account changes.
    func close() {
        turn += 1
        round += 1
        confirmed = Self.unknown
        now = Self.unknown
        state = .loading
        isNotSaved = false
    }

    /// One after the other, so that the last change wins.
    private func sync(
        before: FfiEndlessSettings, edit: FfiEndlessSettings? = nil, replay: Bool = false, useLocal: Bool? = nil
    ) -> Task<Void, Never> {
        turn += 1
        let (turn, round) = (turn, round)
        let previous = running
        let asked = core()
        let task = Task {
            await previous?.value
            guard let asked, core() === asked else { return }
            do {
                let answer = try await asked.syncEndlessSettings(
                    previous: before, edit: edit, replay: replay, useLocal: useLocal)
                if round == self.round, answer.sync != .unavailable { confirmed = answer.settings }
                guard turn == self.turn else { return }
                state = answer.sync
                if answer.sync != .unavailable { return now = answer.settings }
            } catch {
                guard turn == self.turn else { return }
                if edit == nil { state = .unavailable }
            }
            guard edit != nil else { return }
            now = confirmed
            isNotSaved = true
        }
        running = task
        return task
    }
}
