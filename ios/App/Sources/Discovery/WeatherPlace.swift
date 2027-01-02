import CoreLocation
import Observation
import SoulbeetCore

/// Roughly where the phone is: one decimal, which is about 11 km.
struct Place: Equatable, Sendable {
    let latitude: Double
    let longitude: Double

    init?(_ latitude: Double, _ longitude: Double) {
        guard (-90...90).contains(latitude), (-180...180).contains(longitude) else { return nil }
        // Adding zero turns -0 into 0.
        self.latitude = (latitude * 10).rounded() / 10 + 0
        self.longitude = (longitude * 10).rounded() / 10 + 0
        // That is what a phone says that does not know.
        if self.latitude == 0, self.longitude == 0 { return nil }
    }
}

/// What the listener answered when iOS asked.
enum Permission { case unasked, denied, allowed }

/// What iOS knows about the place.
@MainActor
protocol PlaceFinder: AnyObject {
    var permission: Permission { get }
    /// iOS asks only once. After that, this answers what was chosen then.
    func ask() async -> Bool
    func find() async -> Place?
}

/// Lets the server choose mixes for the weather where the phone is. Only while the app is on screen, and only for who wants it.
@MainActor
@Observable
final class WeatherPlace {
    /// What iOS said last. It is unasked again on a new phone, and after the listener allowed it only once.
    private var permission = Permission.allowed
    /// Nobody knows the place, so the server uses something else.
    private(set) var isMissing = false
    @ObservationIgnored var isOnScreen = false

    /// Only in memory.
    @ObservationIgnored private var place: Place?
    @ObservationIgnored private var lastLook: Date?
    /// Goes up with every change. What was asked before does not count any more.
    @ObservationIgnored private var round = 0
    /// The question of iOS is on screen.
    @ObservationIgnored private var isAsking = false
    private static let patience: TimeInterval = 15 * 60

    private let settings: AppSettings
    private let finder: any PlaceFinder
    private let now: () -> Date
    private let sync: () async -> Void
    private let core: () -> (any SessionCore)?

    init(
        settings: AppSettings, finder: any PlaceFinder, now: @escaping () -> Date = { .now }, sync: @escaping () async -> Void,
        core: @escaping () -> (any SessionCore)?
    ) {
        self.settings = settings
        self.finder = finder
        self.now = now
        self.sync = sync
        self.core = core
    }

    var isOn: Bool { settings.usesPlaceForWeather && permission == .allowed }
    /// The listener wants it, and only iOS stands in the way.
    var needsPermission: Bool { settings.usesPlaceForWeather && permission == .denied }

    func turn(on: Bool) async {
        settings.usesPlaceForWeather = on
        forget()
        guard on else { return await sync() }
        let round = round
        isAsking = true
        let isAllowed = await finder.ask()
        isAsking = false
        guard round == self.round else { return }
        permission = isAllowed ? .allowed : .denied
        if isAllowed { await look() }
    }

    /// It can change in the settings of iOS at any time.
    func checkPermission() {
        guard settings.usesPlaceForWeather, !isAsking, permission != finder.permission else { return }
        forget()
        permission = finder.permission
        if permission == .allowed { Task { await look() } }
    }

    /// Call before every sync, which then brings the mixes for the place.
    func prepare() {
        checkPermission()
        guard isOn, !isAsking else { return }
        if let place { send(place) }
        if isOnScreen, lastLook.map({ now().timeIntervalSince($0) > Self.patience }) ?? true { Task { await look() } }
    }

    private func look() async {
        lastLook = now()
        let round = round
        let found = await finder.find()
        guard round == self.round else { return }
        isMissing = found == nil && place == nil
        guard let found, found != place else { return }
        place = found
        send(found)
        await sync()
    }

    private func forget() {
        round += 1
        if place != nil { send(nil) }
        (place, lastLook, isMissing, permission) = (nil, nil, false, .allowed)
    }

    private func send(_ place: Place?) { core()?.setWeatherCoordinates(lat: place?.latitude, lon: place?.longitude) }

    /// Call when the account changes. The next one may be on a server of somebody else.
    func close() {
        settings.usesPlaceForWeather = false
        forget()
    }
}

@MainActor
final class SystemPlaces: NSObject, PlaceFinder, CLLocationManagerDelegate {
    private lazy var manager: CLLocationManager = {
        let manager = CLLocationManager()
        manager.desiredAccuracy = kCLLocationAccuracyReduced
        manager.delegate = self
        return manager
    }()
    private var asking: [CheckedContinuation<Void, Never>] = []
    private var looking: [CheckedContinuation<Place?, Never>] = []

    var permission: Permission {
        switch manager.authorizationStatus {
        case .notDetermined: .unasked
        case .authorizedWhenInUse, .authorizedAlways: .allowed
        default: .denied
        }
    }

    func ask() async -> Bool {
        if manager.authorizationStatus == .notDetermined {
            await withCheckedContinuation {
                asking.append($0)
                manager.requestWhenInUseAuthorization()
            }
        }
        return permission == .allowed
    }

    func find() async -> Place? {
        guard permission == .allowed else { return nil }
        return await withCheckedContinuation {
            looking.append($0)
            if looking.count == 1 { manager.requestLocation() }
        }
    }

    private func found(_ place: Place?) {
        let waiting = looking
        looking = []
        for one in waiting { one.resume(returning: place) }
    }

    // iOS calls these where the manager was made, which is the main thread.

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        guard manager.authorizationStatus != .notDetermined else { return }
        MainActor.assumeIsolated {
            let waiting = asking
            asking = []
            for one in waiting { one.resume() }
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        let place = locations.last.flatMap { Place($0.coordinate.latitude, $0.coordinate.longitude) }
        MainActor.assumeIsolated { found(place) }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: any Error) {
        MainActor.assumeIsolated { found(nil) }
    }
}
