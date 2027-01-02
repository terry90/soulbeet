import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class TasteSettingsTests {
    private static let path = "/api/discovery/culture-profile"
    private let bench: ServerBench
    private let taste: TasteSettings
    private var syncs = 0

    static func profile(country: String? = "FR", city: String? = "Lyon, FR", balance: Double = 0.45) -> String {
        let text = { (value: String?) in value.map { "\"\($0)\"" } ?? "null" }
        return #"{"home_country":\#(text(country)),"preferred_languages":["fr"],"local_culture_ratio":\#(balance),"inferred_area_weights":[["GB",0.3],["FR",0.5],["US",0.2]],"inferred_local_tags":["chanson","french electro"],"weather_city":\#(text(city)),"weather_lat":45.7,"weather_lon":4.8}"#
    }

    init() async throws {
        bench = try await ServerBench()
        weak var owner: TasteSettingsTests?
        taste = TasteSettings(
            reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection), connection: bench.connection,
            sync: { owner?.syncs += 1 })
        owner = self
        bench.replies[Self.path] = Self.profile()
    }

    private var sent: [NSDictionary] {
        bench.server.requests.filter { $0.method == "POST" && $0.url.path() == Self.path }.compactMap { $0.json["req"] as? NSDictionary }
    }

    @Test func readsTheAccount() async throws {
        #expect(taste.note?.word == .tasteLoading)
        await taste.load()
        let known = try #require(taste.known)
        #expect(known.choices == TasteChoices(country: "FR", city: "Lyon, FR", balance: 0.45) && taste.note == nil)
        #expect(known.inferredLocalTags == ["chanson", "french electro"] && known.preferredLanguages == ["fr"])
    }

    /// The biggest first, and together they are everything that is shown.
    @Test func originsAreShares() async throws {
        await taste.load()
        #expect(taste.known?.origins.map(\.code) == ["FR", "GB", "US"] && taste.known?.origins.map(\.percent) == [50, 30, 20])
    }

    @Test func onlyChangesAreSent() async throws {
        await taste.load()
        var new = try #require(taste.known?.choices)
        #expect(!taste.canSave(new))
        new.city = " Lyon, FR "
        #expect(!taste.canSave(new))
        new.balance = 0.6
        #expect(taste.canSave(new))
        bench.replies[Self.path] = Self.profile(balance: 0.6)
        #expect(await taste.save(new))
        #expect(sent == [["local_culture_ratio": 0.6]] && taste.known?.choices.balance == 0.6)
        // The mixes for the weather come with a sync.
        while syncs == 0 { await Task.yield() }
        #expect(syncs == 1)
    }

    @Test func emptyClears() async throws {
        await taste.load()
        bench.replies[Self.path] = Self.profile(country: nil, city: nil)
        #expect(await taste.save(TasteChoices(country: "", city: " ", balance: 0.45)))
        #expect(sent == [["home_country": "", "weather_city": ""]] && taste.known?.choices.country == "" && taste.known?.choices.city == "")
    }

    /// What the listener typed stays on the page.
    @Test func anUnknownCityIsSaid() async throws {
        await taste.load()
        bench.replies.set(
            Self.path, .init(status: 500, body: #"{"data":{"ServerError":{"details":{"code":"metadata_not_found"}}}}"#))
        #expect(await !taste.save(TasteChoices(country: "FR", city: "Lyyon", balance: 0.45)))
        #expect(taste.cityIsUnknown && taste.note == nil && !taste.isSaving && syncs == 0)
    }

    @Test func aFailureIsSaid() async throws {
        await taste.load()
        bench.replies.set(Self.path, .init(status: 503))
        #expect(await !taste.save(TasteChoices(country: "FR", city: "Paris", balance: 0.45)))
        #expect(taste.note?.word == .notSaved && taste.note?.isProblem == true && taste.known != nil)
        await taste.load()
        #expect(taste.note?.word == .tasteFailed && taste.canRetry)
    }

    @Test func anOlderServerIsSaid() async {
        bench.replies.all.withLock { $0 = [:] }
        await taste.load()
        #expect(taste.note?.word == .updateServer && !taste.canRetry)
    }

    @Test func offlineItCannotBeChanged() async throws {
        await taste.load()
        bench.connection.settings.isOfflineOnly = true
        defer { bench.connection.settings.isOfflineOnly = false }
        #expect(taste.note?.word == .tasteOffline && !taste.canSave(TasteChoices(country: "DE", city: "", balance: 0.1)))
    }

    /// Another device may have changed something else meanwhile.
    @Test func changesFromElsewhereJoin() {
        let old = TasteChoices(country: "FR", city: "Lyon", balance: 0.4)
        let mine = TasteChoices(country: "DE", city: "Lyon", balance: 0.4)
        #expect(mine.joining(TasteChoices(country: "US", city: "Paris", balance: 0.5), since: old) == TasteChoices(country: "DE", city: "Paris", balance: 0.5))
    }

    @Test func countriesHaveNames() {
        let german = Locale(identifier: "de")
        #expect(countryName("FR", in: german) == "Frankreich" && countryName("GLOBAL", in: german) == "GLOBAL")
        let all = countries(in: german)
        #expect(all.contains { $0.code == "DE" && $0.name == "Deutschland" } && all.allSatisfy { $0.code.count == 2 } && all.count > 200)
        #expect(all.first { $0.name.hasPrefix("Ö") }.map { found in all.firstIndex { $0.code == found.code }! < all.firstIndex { $0.code == "PK" }! } == true)
    }
}
