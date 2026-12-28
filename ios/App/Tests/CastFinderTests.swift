import Foundation
import Network
import Testing

@testable import Soulbeet

@MainActor
struct CastFinderTests {
    private func speaker(_ id: String?, _ name: String?, model: String? = "Google Nest Mini") -> CastSpeaker? {
        var record: [String: String] = [:]
        record["id"] = id
        record["fn"] = name
        record["md"] = model
        return CastSpeaker(record: record, endpoint: .service(name: name ?? "", type: "_googlecast._tcp", domain: "local.", interface: nil))
    }

    @Test func readsWhatASpeakerSaysAboutItself() {
        #expect(speaker("1", "Kitchen")?.name == "Kitchen" && speaker("1", "Kitchen")?.model == "Google Nest Mini")
        #expect(speaker("1", nil)?.name == "Google Nest Mini" && speaker("1", "")?.name == "Google Nest Mini")
        #expect(speaker("1", nil, model: nil)?.name == "Speaker")
        #expect(speaker(nil, "Kitchen") == nil && speaker("", "Kitchen") == nil)
    }

    @Test func listsEachOnceByName() {
        let finder = CastFinder()
        finder.show([speaker("3", "Room 10"), speaker("1", "Room 2"), speaker("2", "Bath"), speaker("1", "Room 2")].compactMap(\.self))
        #expect(finder.speakers.map(\.name) == ["Bath", "Room 2", "Room 10"])
        finder.show([speaker("2", "Bath")].compactMap(\.self))
        #expect(finder.speakers.map(\.id) == ["2"])
    }

    @Test func knowsAMissingPermission() {
        let finder = CastFinder()
        finder.changed(.waiting(.dns(-65570)))
        #expect(finder.isDenied)
        finder.changed(.ready)
        #expect(!finder.isDenied)
        finder.changed(.waiting(.posix(.ENETDOWN)))
        #expect(!finder.isDenied)
    }
}
