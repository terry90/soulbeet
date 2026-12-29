import Foundation
import Network
import Observation

struct CastSpeaker: Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    let model: String
    let endpoint: NWEndpoint

    /// From what the speaker says about itself on the network.
    init?(record: [String: String], endpoint: NWEndpoint) {
        guard let id = record["id"], !id.isEmpty else { return nil }
        self.id = id
        self.endpoint = endpoint
        model = record["md"] ?? ""
        let name = record["fn"] ?? ""
        self.name = !name.isEmpty ? name : !model.isEmpty ? model : "Speaker"
    }

    /// Each speaker once, by name.
    static func sorted(_ found: [CastSpeaker]) -> [CastSpeaker] {
        var ids = Set<String>()
        return found.filter { ids.insert($0.id).inserted }.sorted {
            let order = $0.name.localizedStandardCompare($1.name)
            return order == .orderedSame ? $0.id < $1.id : order == .orderedAscending
        }
    }
}

/// Looks for Google Cast speakers on the Wi-Fi. The first time, iOS asks the listener for permission.
@MainActor
@Observable
final class CastFinder {
    private(set) var speakers: [CastSpeaker] = []
    /// The listener did not let the app look around in the local network.
    private(set) var isDenied = false
    @ObservationIgnored private var browser: NWBrowser?
    @ObservationIgnored private var users = 0
    @ObservationIgnored private let looks: Bool

    /// Without `looks`, it shows only what it is told.
    init(looks: Bool = true) { self.looks = looks }

    /// Goes on until everybody who started it has stopped it.
    func start() {
        users += 1
        browse()
    }

    private func browse() {
        guard looks, browser == nil else { return }
        let browser = NWBrowser(for: .bonjourWithTXTRecord(type: "_googlecast._tcp", domain: nil), using: .tcp)
        self.browser = browser
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            let found = results.compactMap { result -> CastSpeaker? in
                guard case .bonjour(let record) = result.metadata else { return nil }
                return CastSpeaker(record: record.dictionary, endpoint: result.endpoint)
            }
            MainActor.assumeIsolated { self?.show(found) }
        }
        browser.stateUpdateHandler = { [weak self] state in
            MainActor.assumeIsolated { self?.changed(state) }
        }
        browser.start(queue: .main)
    }

    /// What was found stays, for a page that opens again.
    func stop() {
        users = max(0, users - 1)
        if users == 0 { end() }
    }

    private func end() {
        browser?.cancel()
        browser = nil
    }

    func show(_ found: [CastSpeaker]) {
        let new = CastSpeaker.sorted(found)
        if new != speakers { speakers = new }
    }

    func changed(_ state: NWBrowser.State) {
        switch state {
        case .waiting(let error), .failed(let error):
            isDenied = isDenial(error)
            if case .failed = state { end() }
        case .ready: isDenied = false
        default: break
        }
    }
}

/// What iOS answers when the permission is missing (kDNSServiceErr_PolicyDenied).
func isDenial(_ error: NWError) -> Bool { if case .dns(-65570) = error { true } else { false } }
