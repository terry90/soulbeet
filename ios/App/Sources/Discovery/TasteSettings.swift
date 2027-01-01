import Foundation
import Observation
import SoulbeetCore

/// Where the music that the account likes comes from, and what the server chooses its mixes for.
struct TasteProfile: Decodable, Equatable, Sendable {
    struct Origin: Decodable, Equatable, Sendable {
        let code: String
        let weight: Double

        init(from decoder: any Decoder) throws {
            var pair = try decoder.unkeyedContainer()
            (code, weight) = (try pair.decode(String.self), try pair.decode(Double.self))
        }
    }

    let homeCountry: String?
    let preferredLanguages: [String]
    let localCultureRatio: Double
    let inferredAreaWeights: [Origin]
    let inferredLocalTags: [String]
    let weatherCity: String?

    var choices: TasteChoices { TasteChoices(country: homeCountry ?? "", city: weatherCity ?? "", balance: localCultureRatio) }

    /// The biggest ones, as shares of what is shown.
    var origins: [(code: String, percent: Int)] {
        let shown = inferredAreaWeights.filter { $0.weight > 0 && $0.code.unlessBlank != nil }.sorted { $0.weight > $1.weight }.prefix(4)
        let all = shown.reduce(0) { $0 + $1.weight }
        return shown.map { ($0.code.uppercased(), max(Int(($0.weight / all * 100).rounded()), 1)) }
    }
}

/// What the listener can choose. Without a country or a city, they are empty.
struct TasteChoices: Equatable, Sendable {
    static let longestCity = 100
    var country: String
    var city: String
    /// The share of music from the own country, from 0 to 1.
    var balance: Double

    fileprivate var trimmed: Self {
        var new = self
        new.city = city.unlessBlank ?? ""
        return new
    }

    /// What the server has now, with what the listener changed here on top.
    func joining(_ now: Self, since old: Self) -> Self {
        TasteChoices(
            country: country == old.country ? now.country : country, city: city == old.city ? now.city : city,
            balance: balance == old.balance ? now.balance : balance)
    }
}

/// The server keeps them for the whole account.
@MainActor
@Observable
final class TasteSettings {
    /// Nil until the server has answered.
    private(set) var known: TasteProfile?
    private(set) var isSaving = false
    /// The last save did not find the city.
    private(set) var cityIsUnknown = false
    private var problem: SettingsWord?
    /// Goes up when the account changes.
    @ObservationIgnored private var round = 0
    private let reader: ServerReader
    private let writer: ServerWriter
    private let connection: Connection
    private let sync: () async -> Void
    private static let path = "api/discovery/culture-profile"

    init(reader: ServerReader, writer: ServerWriter, connection: Connection, sync: @escaping () async -> Void) {
        self.reader = reader
        self.writer = writer
        self.connection = connection
        self.sync = sync
    }

    /// What the listener should know about them.
    var note: (word: SettingsWord, isProblem: Bool)? {
        if !connection.isOnline { return (.tasteOffline, false) }
        if let problem { return (problem, problem != .updateServer) }
        return known == nil ? (.tasteLoading, false) : nil
    }
    var canRetry: Bool { connection.isOnline && problem == .tasteFailed }

    func canSave(_ new: TasteChoices) -> Bool { known.map { $0.choices != new.trimmed } ?? false && !isSaving && connection.isOnline }

    /// Asks each time: another device may have changed them.
    func load() async {
        guard connection.isOnline, !isSaving else { return }
        let round = round
        do {
            let found = try await reader.read(TasteProfile.self, Self.path)
            guard round == self.round, !isSaving else { return }
            (known, problem, cityIsUnknown) = (found, nil, false)
        } catch {
            guard round == self.round, !isSaving, !Task.isCancelled else { return }
            problem = if case SignInError.notOffered = error { .updateServer } else { .tasteFailed }
        }
    }

    /// Whether the server has it now.
    func save(_ new: TasteChoices) async -> Bool {
        struct Fields: Encodable {
            let home_country: String?
            let local_culture_ratio: Double?
            let weather_city: String?
        }
        guard let old = known?.choices, canSave(new) else { return false }
        let new = new.trimmed
        let round = round
        (isSaving, problem, cityIsUnknown) = (true, nil, false)
        defer { if round == self.round { isSaving = false } }
        do {
            let saved = try await writer.post(
                TasteProfile.self, Self.path,
                [
                    "req": Fields(
                        home_country: new.country == old.country ? nil : new.country,
                        local_culture_ratio: new.balance == old.balance ? nil : new.balance, weather_city: new.city == old.city ? nil : new.city)
                ], patience: 60)
            guard round == self.round else { return false }
            known = saved
            // The mixes for the weather come with it.
            Task { [sync] in await sync() }
            return true
        } catch {
            guard round == self.round else { return false }
            if let refusal = error as? ServerRefusal, refusal.code == "metadata_not_found" { cityIsUnknown = true } else { problem = .notSaved }
            return false
        }
    }

    /// Call when the account changes.
    func close() {
        round += 1
        (known, isSaving, cityIsUnknown, problem) = (nil, false, false, nil)
    }
}

func countryName(_ code: String, in locale: Locale = AppLanguage.shared.locale) -> String {
    guard code.count == 2 else { return code }
    return locale.localizedString(forRegionCode: code) ?? code
}

func countries(in locale: Locale = AppLanguage.shared.locale) -> [(code: String, name: String)] {
    Locale.Region.isoRegions.map(\.identifier).filter { $0.count == 2 && $0.allSatisfy(\.isLetter) }.map { ($0, countryName($0, in: locale)) }
        .sorted { $0.name.compare($1.name, options: .caseInsensitive, locale: locale) == .orderedAscending }
}
