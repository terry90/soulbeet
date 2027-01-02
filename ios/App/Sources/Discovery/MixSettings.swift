import Foundation
import Observation
import SoulbeetCore

/// The mixes of new songs that the server makes. It keeps their settings for the whole account.
@MainActor
@Observable
final class MixSettings {
    /// What can be turned off. A mix goes by its profile.
    enum Part: Equatable { case all, seasonal, mix(String) }

    static let counts = 1...50
    static let days = 1...90
    static let longestName = 255

    /// What the server said last. Nil until then.
    private(set) var known: FfiDiscoveryMixSettings?
    /// The same with the change that is on its way.
    var now: FfiDiscoveryMixSettings? { wanted ?? known }
    private var wanted: FfiDiscoveryMixSettings?
    /// An older server cannot do it.
    private(set) var isOffered = true
    private(set) var problem: SettingsWord?
    /// Goes up when the account changes.
    @ObservationIgnored private var round = 0
    private let connection: Connection
    private let core: () -> (any SessionCore)?

    init(connection: Connection, core: @escaping () -> (any SessionCore)?) {
        self.connection = connection
        self.core = core
    }

    var isSaving: Bool { wanted != nil }
    var canChange: Bool { known != nil && !isSaving && connection.isOnline }

    /// What the listener should know about them.
    var note: (word: SettingsWord, isProblem: Bool)? {
        if !connection.isOnline { return (.mixesOffline, false) }
        if let problem { return (problem, true) }
        if !isOffered { return (.updateServer, false) }
        guard let known else { return (.loadingChoice, false) }
        return known.playlistRepairNeeded ? (.playlistFailed, true) : nil
    }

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
            if round == self.round, !isSaving, !Task.isCancelled { problem = .mixesFailed }
        }
    }

    // MARK: Turning on and off

    /// The only mix that is on. It stays on: the switch above stops everything.
    var last: String? {
        let on = now?.mixes.filter(\.enabled) ?? []
        return on.count == 1 ? on.first?.profile : nil
    }

    /// The names of what stops with it.
    func stopped(by part: Part) -> [String] {
        guard let known else { return [] }
        let active = known.enabled ? known.mixes.filter(\.enabled) : []
        switch part {
        case .all: return active.map { $0.shownName() }
        case .mix(let profile): return active.filter { $0.profile == profile }.map { $0.shownName() }
        case .seasonal: return [SettingsWord.seasonal.text]
        }
    }

    /// Whether the server has it now.
    @discardableResult func turn(_ part: Part, on: Bool) async -> Bool {
        if !on, let last, part == .mix(last) { return false }
        return await change { settings in
            switch part {
            case .all: settings.enabled = on
            case .seasonal: settings.seasonal = on
            case .mix(let profile):
                guard let place = settings.mixes.firstIndex(where: { $0.profile == profile }) else { return }
                settings.mixes[place].enabled = on
            }
        }
    }

    @discardableResult func skipLive(_ on: Bool) async -> Bool { await change { $0.skipLive = on } }

    // MARK: One mix

    /// Songs that were not kept can then be deleted sooner.
    func shortens(_ new: FfiDiscoveryMix) -> Bool { known?.mixes.contains { $0.profile == new.profile && new.days < $0.days } ?? false }

    func canName(_ name: String) -> Bool { (1...Self.longestName).contains((name.unlessBlank ?? "").unicodeScalars.count) }

    func canSave(_ new: FfiDiscoveryMix) -> Bool {
        canName(new.name) && Self.counts.contains(Int(new.trackCount)) && Self.days.contains(Int(new.days))
    }

    /// Whether the server has it now.
    func save(_ mix: FfiDiscoveryMix) async -> Bool {
        guard canSave(mix) else { return false }
        return await change { settings in
            guard let place = settings.mixes.firstIndex(where: { $0.profile == mix.profile }) else { return }
            settings.mixes[place] = mix
            settings.mixes[place].name = mix.name.unlessBlank ?? mix.name
        }
    }

    private func change(_ edit: (inout FfiDiscoveryMixSettings) -> Void) async -> Bool {
        guard let core = core(), let old = known, canChange else { return false }
        var new = old
        edit(&new)
        guard new != old else { return true }
        let round = round
        wanted = new
        problem = nil
        defer { if round == self.round { wanted = nil } }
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
            if let now, now.hasSameChoices(as: new) { return true }
            problem = .mixesFailed
            return false
        }
    }

    /// Call when the account changes.
    func close() {
        round += 1
        known = nil
        wanted = nil
        isOffered = true
        problem = nil
    }
}

extension FfiDiscoveryMixSettings {
    fileprivate func hasSameChoices(as other: Self) -> Bool {
        enabled == other.enabled && seasonal == other.seasonal && skipLive == other.skipLive && mixes == other.mixes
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

    /// The names that the server gives by itself follow the language.
    func shownName(in bundle: Bundle = AppLanguage.shared.bundle) -> String {
        switch (profile, name) {
        case ("conservative", "Comfort Zone"): SettingsWord.comfortZone.text(in: bundle)
        case ("balanced", "Fresh Picks"): SettingsWord.freshPicks.text(in: bundle)
        case ("adventurous", "Deep Cuts"): SettingsWord.deepCuts.text(in: bundle)
        default: name
        }
    }
}

func mixText(_ mix: FfiDiscoveryMix) -> String {
    "\(SettingsWord.songs.text(count: Int(mix.trackCount))) · \(SettingsWord.daysToDecide.text(count: Int(mix.days)))"
}
