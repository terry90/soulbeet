import Observation
import SoulbeetCore

/// The mixes of new songs that the server makes. It keeps their settings for the whole account.
@MainActor
@Observable
final class MixSettings {
    /// What a change does that cannot be taken back.
    enum Risk { case fewerDays, turnsOff }

    static let counts = 1...50
    static let days = 1...90
    static let longestName = 255

    /// Nil until the server has answered.
    private(set) var known: FfiDiscoveryMixSettings?
    /// An older server cannot do it.
    private(set) var isOffered = true
    private(set) var isSaving = false
    private(set) var problem: String?
    /// Goes up when the account changes.
    @ObservationIgnored private var round = 0
    private let connection: Connection
    private let core: () -> (any SessionCore)?

    init(connection: Connection, core: @escaping () -> (any SessionCore)?) {
        self.connection = connection
        self.core = core
    }

    var canChange: Bool { known != nil && !isSaving && connection.isOnline }

    /// Asks each time: another device may have changed them.
    func load() async {
        guard let core = core(), connection.isOnline, !isSaving else { return }
        let round = round
        do {
            let found = try await core.discoveryMixSettings()
            guard round == self.round, !isSaving else { return }
            known = found
            isOffered = found != nil
            problem = nil
        } catch {
            if round == self.round, !isSaving, !Task.isCancelled { problem = "Your account could not be reached." }
        }
    }

    func risks(of new: FfiDiscoveryMix) -> [Risk] {
        guard let old = known?.mixes.first(where: { $0.profile == new.profile }) else { return [] }
        return (new.days < old.days ? [.fewerDays] : []) + (old.enabled && !new.enabled ? [.turnsOff] : [])
    }

    /// Says what is wrong with it.
    func objection(to new: FfiDiscoveryMix) -> String? {
        let name = new.name.unlessBlank ?? ""
        if name.isEmpty { return "The mix needs a name." }
        if name.unicodeScalars.count > Self.longestName { return "The name is too long." }
        guard Self.counts.contains(Int(new.trackCount)), Self.days.contains(Int(new.days)) else { return "Choose 1 to 50 songs and 1 to 90 days." }
        if !new.enabled, let known, !known.mixes.contains(where: { $0.enabled && $0.profile != new.profile }) {
            return "To stop all mixes, turn off Discovery Mixes."
        }
        return nil
    }

    /// Whether the server has it now.
    func save(_ mix: FfiDiscoveryMix) async -> Bool {
        if let objection = objection(to: mix) {
            problem = objection
            return false
        }
        return await change { settings in
            guard let place = settings.mixes.firstIndex(where: { $0.profile == mix.profile }) else { return }
            settings.mixes[place] = mix
            settings.mixes[place].name = mix.name.unlessBlank ?? mix.name
        }
    }

    func setOn(_ on: Bool) async -> Bool { await change { $0.enabled = on } }

    private func change(_ edit: (inout FfiDiscoveryMixSettings) -> Void) async -> Bool {
        guard let core = core(), let old = known, !isSaving else { return false }
        guard connection.isOnline else {
            problem = "This needs a connection to your server."
            return false
        }
        var new = old
        edit(&new)
        guard new != old else { return true }
        let round = round
        isSaving = true
        problem = nil
        defer { if round == self.round { isSaving = false } }
        do {
            let saved = try await core.setDiscoveryMixSettings(expected: old, updated: new)
            guard round == self.round else { return false }
            known = saved
            return true
        } catch {
            guard round == self.round else { return false }
            // It may have been saved although the answer was lost, so what counts is what the server has now.
            let now = try? await core.discoveryMixSettings()
            guard round == self.round else { return false }
            if let now { known = now }
            if case FfiError.ServerHttp(let status, _) = error, status == 409 {
                problem = "Changed on another device. Check it and save again."
            } else {
                problem = "Not saved. \(plainText(error))"
            }
            return false
        }
    }

    /// Call when the account changes.
    func close() {
        round += 1
        known = nil
        isOffered = true
        isSaving = false
        problem = nil
    }
}

extension FfiDiscoveryMix {
    /// What the server has now, with what the listener changed here on top.
    func joining(_ now: Self, since old: Self) -> Self {
        var both = now
        if enabled != old.enabled { both.enabled = enabled }
        if name != old.name { both.name = name }
        if trackCount != old.trackCount { both.trackCount = trackCount }
        if days != old.days { both.days = days }
        return both
    }
}

func mixText(_ mix: FfiDiscoveryMix) -> String {
    guard mix.enabled else { return "Off" }
    return "\(mix.trackCount == 1 ? "1 song" : "\(mix.trackCount) songs") · \(mix.days == 1 ? "1 day" : "\(mix.days) days")"
}
