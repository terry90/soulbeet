import Foundation
import Testing

@testable import Soulbeet

struct PassedSongsTests {
    private let three = [("a", 200.0), ("b", 200.0), ("c", 200.0)].map { (id: $0.0, seconds: $0.1) }

    @Test(arguments: [371.0, 380, 390, 4000])
    func whatHadTheTimeCounts(elapsed: Double) {
        #expect(passedSongs(three, from: 50, to: 30, elapsed: elapsed) == [.init(id: "a", ago: 430), .init(id: "b", ago: 230)])
    }

    @Test func skippedSongsDoNotCount() {
        #expect(passedSongs(three, from: 50, to: 30, elapsed: 100) == nil)
        #expect(passedSongs(three, from: 50, to: 30, elapsed: 365) == nil)
    }

    @Test func veryShortSongsNeverCount() {
        #expect(passedSongs([("a", 200), ("b", 20), ("c", 200)], from: 0, to: 5, elapsed: 230)?.map(\.id) == ["a"])
    }

    @Test func theSameSongIsNotPassed() {
        #expect(passedSongs([("a", 200)], from: 10, to: 60, elapsed: 50) == [])
        #expect(passedSongs([], from: 0, to: 0, elapsed: 10) == nil)
    }
}

struct CastMemoryTests {
    @Test func remembersForTwelveHours() throws {
        let name = "CastMemoryTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let memory = CastMemory(defaults: defaults), now = Date.now
        #expect(memory.load() == nil)
        let entry = CastMemory.Entry(speaker: "k", session: "s", date: now)
        memory.save(entry)
        #expect(memory.load(now: now + 3600) == entry && memory.load(now: now + 13 * 3600) == nil)
        #expect(memory.load(now: now - 60) == nil)
        memory.clear()
        #expect(memory.load(now: now) == nil)
    }
}
