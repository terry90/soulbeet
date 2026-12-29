import Observation
import SoulbeetCore

/// Whether plays of Discovery songs count. The server keeps this for the whole account.
@MainActor
@Observable
final class DiscoveryPlays {
    /// Nil until the server has answered.
    var isOn: Bool? { wanted ?? known?.enabled }
    var isSaving: Bool { wanted != nil }
    private var known: FfiDiscoveryHistory?
    private var wanted: Bool?
    @ObservationIgnored private let core: () -> (any SessionCore)?

    init(core: @escaping () -> (any SessionCore)?) { self.core = core }

    /// Asks each time: another device may have changed it.
    func load() async {
        known = nil
        known = try? await core()?.refreshDiscoveryHistory()
    }

    func set(_ on: Bool) async throws {
        guard let core = core(), let known, !isSaving else { return }
        wanted = on
        defer { wanted = nil }
        self.known = try await core.setDiscoveryHistory(expected: known, enabled: on)
    }
}
