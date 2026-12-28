import Foundation
import Network
import Observation

/// What iOS says about the network, unless the user wants none. A server that is down does not show here.
@MainActor
@Observable
final class Connection {
    let settings: AppSettings
    var isOnline: Bool { hasNetwork && !settings.isOfflineOnly }
    private var hasNetwork = true
    /// Mobile data, a hotspot or Low Data Mode.
    private(set) var isLimited = false
    /// For what is streamed now.
    var quality: StreamQuality { isLimited ? settings.mobileQuality : settings.wifiQuality }
    private let monitor = NWPathMonitor()

    init(settings: AppSettings = AppSettings()) { self.settings = settings }

    func start() {
        monitor.pathUpdateHandler = { [weak self] path in
            let isOnline = path.status == .satisfied
            let isLimited = path.isExpensive || path.isConstrained
            MainActor.assumeIsolated { self?.update(isOnline: isOnline, isLimited: isLimited) }
        }
        monitor.start(queue: .main)
    }

    func update(isOnline: Bool, isLimited: Bool) {
        if hasNetwork != isOnline { hasNetwork = isOnline }
        if self.isLimited != isLimited { self.isLimited = isLimited }
    }
}
