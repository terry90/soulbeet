import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct CatalogSlotTests {
    /// The table of Soulbeet itself, which its website and Android app are tested with.
    private static let cases: [String] = {
        let project = URL(filePath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let table = project.appending(path: "vendor/soulbeet/lib/shared/tests/standing_cases.txt")
        let text = (try? String(contentsOf: table, encoding: .utf8)) ?? ""
        return text.split(separator: "\n").map(String.init).filter { !$0.hasPrefix("#") }
    }()

    @Test func theTableIsThere() { #expect(Self.cases.count > 40) }

    @Test(arguments: cases) func agreesWithSoulbeet(_ line: String) throws {
        let words = line.split(separator: " ").map(String.init)
        try #require(words.count == 5)
        let asked: Asked = try #require(["no": .no, "running": .running, "sent": .sent, "choose": .choose, "failed": .failed][words[0]])
        let own: [String: FfiStanding] = [
            "free": .free, "getting": .getting(percent: nil), "ready": .ready, "failed": .failed(problem: .badFile),
            "left": .needsMatch,
        ]
        let named: [String: FfiStanding] = ["yes": .getting(percent: nil), "left": .notShown]
        let slot = catalogSlot(asked: asked, own: own[words[1]], named: named[words[2]], inLibrary: words[3] == "yes")
        let stands =
            switch slot {
            case .get: "free"
            case .getting: "getting"
            case .choose: "choose"
            case .failed: "failed"
            case .inTransfers: "left"
            case .ready: "ready"
            }
        #expect(stands == words[4])
    }
}
