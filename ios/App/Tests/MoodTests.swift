import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class MoodTests {
    private let bench: ServerBench
    private let moods: MoodStore
    private var told: [String] = []
    private var played: [[String]] = []
    private var chosen = 0

    static func lists(_ tier: String) -> String {
        #"{"tier":"\#(tier)","analyzed_tracks":0,"full_profile_tracks":0,"total_tracks":200,"indexing_active":false,"available_styles":[{"label":"Rock","track_count":40},{"label":"Jazz","track_count":12}],"available_decades":[{"decade":1990,"label":"1990s","start_year":1990,"end_year":1999,"track_count":30}],"presets":[{"id":"late_night_calm","title":"Late Night Calm","subtitle":"Quiet","filter":{"energy_max":45,"bpm_max":105,"feels":["chill","late_night"]}},{"id":"steady","title":"Steady","subtitle":"Even","filter":{"energy_min":15,"energy_max":65}},{"id":"deep_cuts","title":"Deep Cuts","subtitle":"Old friends","filter":{"rotation":"rediscover"}}]}"#
    }
    static func preview(_ count: Int, _ songs: [String] = []) -> String {
        let rows = songs.map { #"{"song_id":"\#($0)","artist":"A","title":"T","owned":true}"# }.joined(separator: ",")
        return #"{"matching_count":\#(count),"eligible_total":200,"tier":"library_only","summary":"","tracks":[\#(rows)]}"#
    }

    init() async throws {
        bench = try await ServerBench()
        let core = bench.core
        core.answers.songs = ["a", "b", "c"].map { .fake($0) }
        weak var owner: MoodTests?
        moods = MoodStore(
            server: MoodServer(reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection)),
            library: LibraryStore { core }, connection: bench.connection, pause: .milliseconds(100),
            choices: { owner?.chosen ?? 0 }, tell: { owner?.told.append($0) }, play: { owner?.played.append($0.map(\.id)) })
        owner = self
        bench.replies["/api/vibe/capabilities"] = Self.lists("library_only")
        bench.replies["/api/vibe/preview"] = Self.preview(3, ["c", "a", "b"])
    }

    private var asked: [NSDictionary] {
        bench.server.requests.filter { $0.url.path() == "/api/vibe/preview" }.compactMap { $0.json["req"] as? NSDictionary }
    }
    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(told) \(moods.countText) \(moods.problem ?? "")", sourceLocation: line)
    }

    @Test func readsTheLists() async throws {
        await moods.load()
        let lists = try #require(moods.lists)
        #expect(lists.availableStyles.map(\.label) == ["Rock", "Jazz"] && lists.availableDecades.first?.years == 1990...1999)
        try await eventually { self.moods.count == 3 }
        #expect(moods.countText == "3 songs match." && moods.canPlay)
    }

    @Test func withoutAnalysisOnlyDeepCutsIsOffered() async throws {
        await moods.load()
        let lists = try #require(moods.lists)
        #expect(lists.quick.map(\.id) == ["deep_cuts"] && !lists.hasEnergy && !lists.hasFeel)
    }

    @Test func analysisBringsTheRest() async throws {
        bench.replies["/api/vibe/capabilities"] = Self.lists("basic_audio")
        await moods.load()
        #expect(moods.lists?.quick.map(\.id) == ["steady", "deep_cuts"] && moods.lists?.hasEnergy == true && moods.lists?.hasFeel == false)
        bench.replies["/api/vibe/capabilities"] = Self.lists("full_audio")
        await moods.load()
        #expect(moods.lists?.quick.count == 3 && moods.lists?.hasEnergy == true && moods.lists?.hasFeel == true)
    }

    @Test func limitsAreKept() {
        var filter = MoodFilter()
        for number in 0..<20 {
            filter.toggle(style: "s\(number)")
            filter.toggle(feel: "f\(number)")
        }
        #expect(filter.styles.count == 12 && filter.feels.count == 8)
        filter.toggle(style: "s0")
        #expect(!filter.styles.contains("s0"))
        filter.setEnergy(max: 40)
        filter.setEnergy(min: 70)
        #expect(filter.energyMin == 70 && filter.energyMax == 70)
        filter.setEnergy(max: 20)
        #expect(filter.energyMin == 20 && filter.energyMax == 20)
        filter.setEnergy(min: -5)
        filter.setEnergy(max: 500)
        #expect(filter.energyMin == 0 && filter.energyMax == 100)
        filter.setPace(min: 1)
        filter.setPace(max: 999)
        #expect(filter.paceMin == 30 && filter.paceMax == 260)
    }

    @Test func emptyValuesAreLeftOut() async throws {
        moods.filter.toggle(style: "Rock")
        moods.filter.years = 1990...1999
        try await eventually { self.asked.count == 1 }
        #expect(asked.first?["filter"] as? NSDictionary == ["styles": ["Rock"], "year_range": [1990, 1999], "rotation": "all_library"])
    }

    @Test func aChangeAsksAfterAMoment() async throws {
        moods.filter.toggle(style: "Rock")
        moods.filter.toggle(style: "Jazz")
        moods.filter.rotation = .favorites
        #expect(moods.count == nil && moods.countText == "Counting…" && !moods.canPlay)
        try await eventually { self.moods.count == 3 }
        try await Task.sleep(for: .milliseconds(200))
        #expect(asked.count == 1 && (asked.first?["filter"] as? NSDictionary)?["rotation"] as? String == "favorites_only")
    }

    @Test func anOlderAnswerIsDropped() async throws {
        let slow = SlowMoods()
        let core = bench.core
        let moods = MoodStore(
            server: slow, library: LibraryStore { core }, connection: bench.connection, pause: .zero, choices: { 0 }, tell: { _ in }, play: { _ in })
        moods.filter.rotation = .unheard
        try await eventually { slow.waiting.count == 1 }
        moods.filter.rotation = .favorites
        try await eventually { slow.waiting.count == 2 }
        slow.waiting[1].resume(returning: MoodPreview(matchingCount: 2, tracks: []))
        try await eventually { moods.count == 2 }
        slow.waiting[0].resume(returning: MoodPreview(matchingCount: 99, tracks: []))
        try await Task.sleep(for: .milliseconds(50))
        #expect(moods.count == 2)
    }

    @Test func playSendsANewSeed() async throws {
        await moods.load()
        try await eventually { self.moods.canPlay }
        await moods.play()
        await moods.play()
        // In the order of the answer.
        #expect(played == [["c", "a", "b"], ["c", "a", "b"]])
        let sent = asked.suffix(2)
        #expect(sent.allSatisfy { $0["limit"] as? Int == 50 } && Set(sent.compactMap { $0["shuffle_seed"] as? Int }).count == 2)
    }

    @Test func otherMusicGoesFirst() async throws {
        await moods.load()
        try await eventually { self.moods.canPlay }
        async let start: Void = moods.play()
        // One yield is not always enough for it to begin.
        while !moods.isStarting { await Task.yield() }
        chosen += 1
        await start
        #expect(played.isEmpty && !moods.isStarting)
    }

    @Test func noMatchSaysSo() async throws {
        bench.replies["/api/vibe/preview"] = Self.preview(0)
        await moods.load()
        try await eventually { self.moods.count == 0 }
        #expect(moods.countText == "No songs match." && !moods.canPlay)
        await moods.play()
        #expect(played.isEmpty)
    }

    @Test func atMostFiftyPlay() async throws {
        bench.replies["/api/vibe/preview"] = Self.preview(120)
        await moods.load()
        try await eventually { self.moods.count == 120 }
        #expect(moods.countText == "120 songs match. Plays 50.")
    }

    @Test func aServerWithoutMoodsHidesThem() async throws {
        bench.replies["/api/vibe/capabilities"] = "<!DOCTYPE html><html></html>"
        #expect(moods.isOffered)
        await moods.load()
        #expect(!moods.isOffered && moods.problem == "Your server does not offer this yet.")
    }

    @Test func offlineSaysMoodsNeedAConnection() async throws {
        bench.connection.settings.isOfflineOnly = true
        await moods.load()
        #expect(moods.problem == "Moods need a connection to your server." && moods.isOffered && !moods.canPlay)
        #expect(bench.server.requests.isEmpty)
    }

    @Test func aFailedStartIsSaid() async throws {
        await moods.load()
        try await eventually { self.moods.canPlay }
        bench.replies.set("/api/vibe/preview", .init(status: 500, body: "/music/secret"))
        await moods.play()
        #expect(told.last?.hasPrefix("The mood could not start.") == true && !told.contains { $0.contains("secret") } && !moods.isStarting)
    }

    @Test func anotherAccountStartsAnew() async throws {
        await moods.load()
        moods.filter.toggle(style: "Rock")
        moods.close()
        try await Task.sleep(for: .milliseconds(200))
        #expect(moods.lists == nil && moods.filter == MoodFilter() && moods.count == nil)
    }
}

@MainActor
private final class SlowMoods: MoodAsking {
    var waiting: [CheckedContinuation<MoodPreview, any Error>] = []
    func lists() async throws -> MoodLists { throw SignInError.notOffered }
    func preview(_ filter: MoodFilter, limit: Int, seed: UInt64) async throws -> MoodPreview {
        try await withCheckedThrowingContinuation { waiting.append($0) }
    }
}
