import Foundation
import Testing

@testable import Soulbeet

@MainActor
final class FakePlaces: PlaceFinder {
    var isAllowed = false
    /// What the listener answers when iOS asks.
    var allows = true
    var place = Place(45.764, 4.8357)
    private(set) var asks = 0
    private(set) var looks = 0

    func ask() async -> Bool {
        asks += 1
        isAllowed = allows
        return isAllowed
    }

    func find() async -> Place? {
        looks += 1
        await Task.yield()
        return place
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class WeatherPlaceTests {
    private let core = FakeCore()
    private let places = FakePlaces()
    private let settings = AppSettings()
    private let weather: WeatherPlace
    private var syncs = 0
    private var time = Date.now

    init() {
        weak var owner: WeatherPlaceTests?
        weather = WeatherPlace(settings: settings, finder: places, now: { owner?.time ?? .now }, sync: { owner?.syncs += 1 }) { [core] in core }
        owner = self
        weather.isOnScreen = true
    }

    private var sent: [String] { core.journal.all.filter { $0.hasPrefix("weather") } }

    /// Nobody is asked before they want it.
    @Test func startsOff() async {
        weather.prepare()
        weather.checkPermission()
        #expect(!weather.isOn && !weather.needsPermission && places.asks == 0 && places.looks == 0 && sent.isEmpty)
    }

    @Test func onlyTheRoughPlaceIsSent() async {
        await weather.turn(on: true)
        #expect(weather.isOn && sent == ["weather 45.8 4.8"] && syncs == 1)
    }

    @Test func turningOffForgetsThePlace() async {
        await weather.turn(on: true)
        await weather.turn(on: false)
        #expect(!weather.isOn && sent.last == "weather none" && syncs == 2)
        weather.prepare()
        #expect(sent.count == 2 && places.looks == 1)
    }

    @Test func withoutPermissionNothingIsSent() async {
        places.allows = false
        await weather.turn(on: true)
        #expect(!weather.isOn && weather.needsPermission && places.looks == 0 && !sent.contains { $0 != "weather none" })
    }

    /// The listener can change it in the settings of iOS at any time.
    @Test func followsThePermission() async throws {
        places.allows = false
        await weather.turn(on: true)
        places.isAllowed = true
        weather.checkPermission()
        while sent.last != "weather 45.8 4.8" { await Task.yield() }
        #expect(weather.isOn)
        places.isAllowed = false
        weather.checkPermission()
        #expect(weather.needsPermission && sent.last == "weather none")
    }

    /// A new start of the app has a core that knows no place.
    @Test func everySyncHasThePlace() async {
        await weather.turn(on: true)
        weather.prepare()
        #expect(sent == ["weather 45.8 4.8", "weather 45.8 4.8"] && places.looks == 1)
    }

    @Test func looksAgainAfterAWhile() async {
        await weather.turn(on: true)
        time += 16 * 60
        places.place = Place(48.85, 2.35)
        weather.isOnScreen = false
        weather.prepare()
        for _ in 0..<20 { await Task.yield() }
        // Only while the app is on screen.
        #expect(places.looks == 1)
        weather.isOnScreen = true
        weather.prepare()
        while syncs < 2 { await Task.yield() }
        #expect(sent.last == "weather 48.9 2.4" && places.looks == 2)
        // The same place needs no sync of its own.
        time += 16 * 60
        weather.prepare()
        while places.looks < 3 { await Task.yield() }
        for _ in 0..<20 { await Task.yield() }
        #expect(syncs == 2)
    }

    @Test func aMissingPlaceIsSaid() async {
        places.place = nil
        await weather.turn(on: true)
        #expect(weather.isOn && weather.isMissing && syncs == 0)
        // A sync must not look again at once.
        weather.prepare()
        for _ in 0..<20 { await Task.yield() }
        #expect(places.looks == 1)
    }

    /// The next account may be on a server of somebody else.
    @Test func signingOutTurnsItOff() async {
        await weather.turn(on: true)
        weather.close()
        #expect(!weather.isOn && !settings.usesPlaceForWeather && !weather.isMissing)
    }

    @Test func placesAreChecked() {
        #expect(Place(0, 0) == nil && Place(91, 0) == nil && Place(.nan, 4) == nil && Place(0.01, 0.02) == nil)
        #expect(Place(-33.86, 151.21).map { [$0.latitude, $0.longitude] } == [-33.9, 151.2])
    }
}
