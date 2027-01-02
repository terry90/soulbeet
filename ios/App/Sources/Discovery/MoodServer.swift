import Foundation

/// Which songs a mood is made of. Nil and empty mean that everything fits.
struct MoodFilter: Equatable, Sendable {
    enum Rotation: String, CaseIterable, Codable, Sendable {
        case all = "all_library"
        case favorites = "favorites_only"
        case unheard, rediscover
    }

    static let mostStyles = 12
    static let mostFeels = 8
    static let energies = 0...100
    /// In beats per minute.
    static let paces = 30...260

    /// Any of them.
    private(set) var styles: [String] = []
    /// The first and the last year.
    var years: ClosedRange<Int>?
    var rotation = Rotation.all
    private(set) var feels: [String] = []
    private(set) var energyMin: Int?
    private(set) var energyMax: Int?
    private(set) var paceMin: Int?
    private(set) var paceMax: Int?

    var needsEnergy: Bool { energyMin != nil || energyMax != nil || paceMin != nil || paceMax != nil }
    var needsFeel: Bool { !feels.isEmpty }

    /// The server takes only so many.
    mutating func toggle(style: String) { Self.toggle(style, in: &styles, most: Self.mostStyles) }
    mutating func toggle(feel: String) { Self.toggle(feel, in: &feels, most: Self.mostFeels) }

    private static func toggle(_ name: String, in list: inout [String], most: Int) {
        if let place = list.firstIndex(of: name) { list.remove(at: place) } else if list.count < most { list.append(name) }
    }

    // The other end moves along, so that the lower one is never above it.
    mutating func setEnergy(min: Int?) {
        energyMin = min.map(Self.energies.nearest)
        if let low = energyMin, let high = energyMax, low > high { energyMax = low }
    }
    mutating func setEnergy(max: Int?) {
        energyMax = max.map(Self.energies.nearest)
        if let low = energyMin, let high = energyMax, low > high { energyMin = high }
    }
    mutating func setPace(min: Int?) {
        paceMin = min.map(Self.paces.nearest)
        if let low = paceMin, let high = paceMax, low > high { paceMax = low }
    }
    mutating func setPace(max: Int?) {
        paceMax = max.map(Self.paces.nearest)
        if let low = paceMin, let high = paceMax, low > high { paceMin = high }
    }
}

extension ClosedRange<Int> {
    fileprivate func nearest(_ value: Int) -> Int { Swift.min(Swift.max(value, lowerBound), upperBound) }
}

extension MoodFilter: Decodable {
    private enum Key: String, CodingKey { case styles, yearRange, rotation, feels, energyMin, energyMax, bpmMin, bpmMax }

    init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: Key.self)
        styles = Array((try fields.decodeIfPresent([String].self, forKey: .styles) ?? []).prefix(Self.mostStyles))
        feels = Array((try fields.decodeIfPresent([String].self, forKey: .feels) ?? []).prefix(Self.mostFeels))
        rotation = try fields.decodeIfPresent(Rotation.self, forKey: .rotation) ?? .all
        if let ends = try fields.decodeIfPresent([Int].self, forKey: .yearRange), ends.count == 2, ends[0] <= ends[1] {
            years = ends[0]...ends[1]
        }
        setEnergy(min: try fields.decodeIfPresent(Int.self, forKey: .energyMin))
        setEnergy(max: try fields.decodeIfPresent(Int.self, forKey: .energyMax))
        setPace(min: try fields.decodeIfPresent(Int.self, forKey: .bpmMin))
        setPace(max: try fields.decodeIfPresent(Int.self, forKey: .bpmMax))
    }
}

extension MoodFilter: Encodable {
    /// As the server spells them.
    private enum Name: String, CodingKey {
        case styles, rotation, feels
        case years = "year_range"
        case energyMin = "energy_min"
        case energyMax = "energy_max"
        case paceMin = "bpm_min"
        case paceMax = "bpm_max"
    }

    func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: Name.self)
        if !styles.isEmpty { try fields.encode(styles, forKey: .styles) }
        if !feels.isEmpty { try fields.encode(feels, forKey: .feels) }
        if let years { try fields.encode([years.lowerBound, years.upperBound], forKey: .years) }
        try fields.encode(rotation, forKey: .rotation)
        try fields.encodeIfPresent(energyMin, forKey: .energyMin)
        try fields.encodeIfPresent(energyMax, forKey: .energyMax)
        try fields.encodeIfPresent(paceMin, forKey: .paceMin)
        try fields.encodeIfPresent(paceMax, forKey: .paceMax)
    }
}

/// What the listener's library has to choose from.
struct MoodLists: Decodable, Equatable, Sendable {
    struct Style: Decodable, Equatable, Sendable { let label: String }
    struct Era: Decodable, Equatable, Sendable {
        let label: String
        let startYear, endYear: Int
        var years: ClosedRange<Int>? { startYear <= endYear ? startYear...endYear : nil }
    }
    struct Quick: Decodable, Equatable, Sendable, Identifiable {
        let id, title, subtitle: String
        let filter: MoodFilter
        /// For the player. A playlist can have the same id as a mood.
        var sourceID: String { "mood:\(id)" }
    }

    /// How much the server knows about the sound of the songs.
    let tier: String
    let availableStyles: [Style]
    let availableDecades: [Era]
    let presets: [Quick]

    var hasEnergy: Bool { tier == "basic_audio" || hasFeel }
    var hasFeel: Bool { tier == "full_audio" }
    /// Without the analysis they need, they would find next to nothing.
    var quick: [Quick] { presets.filter { (hasEnergy || !$0.filter.needsEnergy) && (hasFeel || !$0.filter.needsFeel) } }
}

struct MoodPreview: Decodable, Equatable, Sendable {
    struct Song: Decodable, Equatable, Sendable { let songId: String }
    let matchingCount: Int
    let tracks: [Song]
}

@MainActor
protocol MoodAsking {
    func lists() async throws -> MoodLists
    /// The same seed gives the same songs.
    func preview(_ filter: MoodFilter, limit: Int, seed: UInt64) async throws -> MoodPreview
}

struct MoodServer: MoodAsking {
    let reader: ServerReader
    let writer: ServerWriter

    func lists() async throws -> MoodLists { try await reader.read(MoodLists.self, "api/vibe/capabilities", patience: 60) }

    func preview(_ filter: MoodFilter, limit: Int, seed: UInt64) async throws -> MoodPreview {
        struct Fields: Encodable {
            let filter: MoodFilter
            let limit: Int
            let shuffle_seed: UInt64
        }
        return try await writer.post(
            MoodPreview.self, "api/vibe/preview", ["req": Fields(filter: filter, limit: limit, shuffle_seed: seed)], patience: 60)
    }
}
