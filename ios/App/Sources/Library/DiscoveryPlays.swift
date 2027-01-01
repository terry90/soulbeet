import Observation
import SoulbeetCore

/// Whether plays of Discovery songs count. The server keeps this for the whole account.
@MainActor
@Observable
final class DiscoveryPlays {
    /// Nil until the server has answered.
    var isOn: Bool? { wanted ?? known?.enabled }
    var isSaving: Bool { wanted != nil }
    /// The last look or change did not work.
    private(set) var canRetry = false
    private var known: FfiDiscoveryHistory?
    private var wanted: Bool?
    private var hasAnswer = false
    /// Goes up when the account changes.
    @ObservationIgnored private var round = 0
    @ObservationIgnored private let core: () -> (any SessionCore)?

    init(core: @escaping () -> (any SessionCore)?) { self.core = core }

    /// Asks each time: another device may have changed it.
    func load() async {
        guard let core = core(), !isSaving else { return }
        let round = round
        do {
            let found = try await core.refreshDiscoveryHistory()
            guard round == self.round, !isSaving else { return }
            (known, hasAnswer, canRetry) = (found, true, false)
        } catch {
            if round == self.round, !isSaving, !Task.isCancelled { canRetry = true }
        }
    }

    func set(_ on: Bool) async throws {
        guard let core = core(), let known, !isSaving else { return }
        let round = round
        wanted = on
        canRetry = false
        defer { if round == self.round { wanted = nil } }
        do {
            let saved = try await core.setDiscoveryHistory(expected: known, enabled: on)
            if round == self.round { self.known = saved }
        } catch {
            if round == self.round { canRetry = true }
            throw error
        }
    }

    /// Why it cannot be changed now.
    func note(isOnline: Bool) -> (word: SettingsWord, isProblem: Bool)? {
        if !isOnline { return (.historyOffline, false) }
        if canRetry { return (.historyFailed, true) }
        return isOn == nil ? (hasAnswer ? .updateServer : .loadingChoice, false) : nil
    }

    func summary(isOnline: Bool) -> SettingsWord {
        if let note = note(isOnline: isOnline), isOn == nil || note.isProblem { return note.word }
        return isOn == true ? .previewsIncluded : .previewsExcluded
    }

    /// Call when the account changes.
    func close() {
        round += 1
        (known, wanted, hasAnswer, canRetry) = (nil, nil, false, false)
    }
}
