import Foundation
import Observation
import SoulbeetCore

extension FfiConnectEvent {
    /// A member's press must not wait for a suspended app to wake up.
    func canDeliver(received: ContinuousClock.Instant, now: ContinuousClock.Instant = .now) -> Bool {
        guard case .memberCommand = self else { return true }
        return received.duration(to: now) <= .seconds(2)
    }
}

protocol MemberRemoteCore: AnyObject, Sendable {
    func memberAccess() async throws -> FfiMemberAccess
    func grantMember(revision: String, deviceId: String, username: String) async throws -> FfiMemberAccess
    func revokeMember(revision: String, grantId: String) async throws -> FfiMemberAccess
    func memberPlayers() async throws -> [FfiMemberPlayer]
    func controlMember(grantId: String, session: String, action: FfiMemberAction) async throws
}

/// Only the open Devices sheet sees other members' music. It never becomes a local track.
@MainActor
@Observable
final class MemberRemote {
    private(set) var selected: String? {
        didSet { cancelExpiry() }
    }
    private(set) var access: FfiMemberAccess?
    private(set) var players: [FfiMemberPlayer] = []
    private(set) var busy = false
    private(set) var failed = false
    private(set) var unavailable = false

    @ObservationIgnored private var current: () -> (any MemberRemoteCore)? = { nil }
    @ObservationIgnored private var visit = 0
    @ObservationIgnored private var change = 0
    @ObservationIgnored private var reading: Task<Void, Never>?
    @ObservationIgnored private var sending: Task<Bool, Never>?
    @ObservationIgnored private var expiry: Task<Void, Never>?
    private let interval: Duration
    private let selectionGrace: Duration

    init(interval: Duration = .seconds(2), selectionGrace: Duration = .seconds(4)) {
        self.interval = interval
        self.selectionGrace = selectionGrace
    }

    func observe(_ source: @escaping @MainActor () -> (any MemberRemoteCore)?) async {
        close()
        guard let core = source(), !Task.isCancelled else { return }
        let visit = visit
        current = { [weak core] in
            guard let core, source() === core else { return nil }
            return core
        }
        defer { if self.visit == visit { close() } }
        while self.visit == visit, !Task.isCancelled, current() != nil {
            if !unavailable && !busy {
                await refresh()?.value
                // Older servers offer only same-account Connect.
                if access == nil && !unavailable { return }
            }
            do { try await Task.sleep(for: interval) } catch { return }
        }
    }

    func close() {
        visit += 1
        current = { nil }
        sending?.cancel()
        sending = nil
        access = nil
        players = []
        selected = nil
        reading?.cancel()
        reading = nil
        busy = false
        failed = false
        unavailable = false
    }

    func select(_ player: FfiMemberPlayer) {
        guard players.contains(where: { $0.grantId == player.grantId }) else { return }
        selected = selected == player.grantId ? nil : player.grantId
    }

    private func cancelExpiry() {
        expiry?.cancel()
        expiry = nil
    }

    // A player may briefly disappear between songs. Keep only the grant ID
    // through that gap, never its song or controls.
    private func updateSelection() {
        guard let selected else { return }
        if players.contains(where: { $0.grantId == selected }) {
            cancelExpiry()
        } else if expiry == nil {
            expiry = Task { [weak self, selectionGrace] in
                do { try await Task.sleep(for: selectionGrace) } catch { return }
                guard !Task.isCancelled else { return }
                self?.selected = nil
            }
        }
    }

    func retry() {
        guard unavailable, !busy else { return }
        refresh()
    }

    @discardableResult
    private func refresh() -> Task<Void, Never>? {
        guard reading == nil, let core = current() else { return nil }
        reading = Task { [visit, change] in
            defer { if self.visit == visit { reading = nil } }
            guard !Task.isCancelled, current() === core else { return }
            await read(core, visit: visit, change: change)
        }
        return reading
    }

    private func read(_ core: any MemberRemoteCore, visit: Int, change: Int) async {
        func stillHere() -> Bool {
            !Task.isCancelled && self.visit == visit && self.change == change && current() === core
        }
        do {
            if access == nil {
                let found = try await core.memberAccess()
                guard stillHere() else { return }
                access = found
            }
            let found = try await core.memberPlayers()
            guard stillHere() else { return }
            players = found
            updateSelection()
            unavailable = false
        } catch {
            guard stillHere() else { return }
            players = []
            selected = nil
            if access == nil, case FfiError.ServerHttp(let status, _) = error, status == 404 || status == 200 {
                unavailable = false
            } else {
                unavailable = true
            }
        }
    }

    func grant(deviceID: String, username: String) async -> Bool {
        let name = username.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !deviceID.isEmpty, !name.isEmpty, let access else { return false }
        let sent = send(edit: true) {
            try await $0.grantMember(revision: access.revision, deviceId: deviceID, username: name)
        }
        return await sent?.value ?? false
    }

    func revoke(_ grant: FfiMemberGrant) {
        guard let access, access.grants.contains(grant) else { return }
        send(edit: true) { try await $0.revokeMember(revision: access.revision, grantId: grant.grantId) }
    }

    func control(_ player: FfiMemberPlayer, _ action: FfiMemberAction) {
        guard !unavailable, players.contains(where: { $0.grantId == player.grantId && $0.session == player.session })
        else { return }
        send(edit: false) {
            try await $0.controlMember(grantId: player.grantId, session: player.session, action: action)
            return nil
        }
    }

    /// The send is never retried, even when the response is lost.
    @discardableResult
    private func send(
        edit: Bool, _ request: @escaping @MainActor (any MemberRemoteCore) async throws -> FfiMemberAccess?
    ) -> Task<Bool, Never>? {
        guard !busy, let core = current() else { return nil }
        let visit = visit
        change += 1
        busy = true
        if edit { failed = false }
        let task = Task {
            defer {
                if self.visit == visit {
                    sending = nil
                    busy = false
                }
            }
            guard !Task.isCancelled, current() === core else { return false }
            do {
                let updated = try await request(core)
                guard !Task.isCancelled, self.visit == visit, current() === core else { return false }
                if let updated {
                    access = updated
                } else {
                    // Give the receiver a moment to report, then replace the old controls
                    // before allowing another press. Never overlap an earlier poll.
                    try await Task.sleep(for: .milliseconds(300))
                    await reading?.value
                    guard !Task.isCancelled, self.visit == visit, current() === core else { return false }
                    await refresh()?.value
                }
                return true
            } catch {
                guard !Task.isCancelled, self.visit == visit, current() === core else { return false }
                if edit {
                    failed = true
                    // Another device may already have changed the grants.
                    let latest = try? await core.memberAccess()
                    guard !Task.isCancelled, self.visit == visit, current() === core else { return false }
                    access = latest
                    if latest != nil { return false }
                }
                players = []
                selected = nil
                unavailable = true
                return false
            }
        }
        sending = task
        return task
    }
}
