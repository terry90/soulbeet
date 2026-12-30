import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// With answers of the real core.
@MainActor
@Suite(.timeLimit(.minutes(1)))
final class PageClipsTests {
    private let server: ClipServer
    private let time = FakeTime()
    private let page: PageClips
    private var asked: [FfiClipAsk] = []
    private var isAway = false

    init() async throws {
        server = try await ClipServer()
        page = PageClips(region: "FR", clock: { [time] in time.now }, wait: { [time] in try await time.wait($0) })
        page.find = { [weak self] ask in
            guard let self else { return nil }
            asked.append(ask)
            return isAway ? nil : try? await server.findClips(ask: ask)
        }
    }

    private func sight(_ keys: [String], words: String? = nil) -> PageClips.Sight {
        PageClips.Sight(keys: keys, words: words, isSettled: true, isOnline: true, isShown: true)
    }
    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(asked.map(\.keys))", sourceLocation: line)
    }

    @Test func asksOnceForTheRowsThatCanBeSeenWhenTheyStandStill() async throws {
        page.look(at: sight(["a", "none", "c", "d"], words: "tide"))
        for key in ["c", "a", "none"] { page.row(key, isSeen: true) }
        try await time.pass(399)
        #expect(asked.isEmpty && page.state(of: "a") == .waiting && page.state(of: nil) == .none)
        try await time.pass(1)
        try await eventually { page.state(of: "a") == .ready }
        // In the order of the page.
        #expect(asked == [FfiClipAsk(keys: ["a", "none", "c"], region: "FR", words: "tide")])
        #expect(page.state(of: "none") == .none && page.state(of: "d") == .waiting)
        #expect(page.clip("a")?.address() == "https://clips.invalid/a" && page.clip("none") == nil)
        // Seen again, it is known.
        page.row("a", isSeen: false)
        page.row("a", isSeen: true)
        try await time.pass(1000)
        #expect(asked.count == 1)
        page.row("d", isSeen: true)
        try await time.pass(400)
        try await eventually { page.state(of: "d") == .ready }
        #expect(asked.last?.keys == ["d"])
    }

    @Test func knowsWhichOtherEditionAPreviewIsFrom() async throws {
        page.look(at: sight(["a", "other"]))
        for key in ["a", "other"] { page.row(key, isSeen: true) }
        try await time.pass(400)
        try await eventually { page.state(of: "other") == .ready }
        #expect(page.clip("a")?.otherEdition() == nil && page.clip("other")?.otherEdition() == "Morning Light (Deluxe)")
    }

    @Test func aSongThatIsThereTwiceIsSeenUntilBothAreGone() async throws {
        page.look(at: sight(["a", "a"]))
        page.row("a", isSeen: true)
        page.row("a", isSeen: true)
        page.row("a", isSeen: false)
        try await time.pass(400)
        try await eventually { page.state(of: "a") == .ready }
        #expect(asked.map(\.keys) == [["a"]])
    }

    @Test func nothingIsAskedWhileTypingOfflineOrCovered() async throws {
        page.row("a", isSeen: true)
        for change: (inout PageClips.Sight) -> Void in [
            { $0.isSettled = false }, { $0.isOnline = false }, { $0.isShown = false }, { $0.keys = [] },
        ] {
            var sight = sight(["a"])
            change(&sight)
            page.look(at: sight)
            try await time.pass(5000)
            #expect(asked.isEmpty)
        }
        page.look(at: sight(["a"]))
        try await time.pass(400)
        try await eventually { page.state(of: "a") == .ready }
        var offline = sight(["a"])
        offline.isOnline = false
        page.look(at: offline)
        #expect(page.state(of: "a") == .waiting && page.clip("a") == nil)
        page.look(at: sight(["a"]))
        #expect(page.state(of: "a") == .ready && asked.count == 1)
    }

    @Test func otherWordsForgetWhatWasKnown() async throws {
        page.look(at: sight(["a"], words: "tide"))
        page.row("a", isSeen: true)
        try await time.pass(400)
        try await eventually { page.state(of: "a") == .ready }
        page.look(at: sight(["a"], words: "tides"))
        #expect(page.state(of: "a") == .waiting)
        try await time.pass(400)
        try await eventually { page.state(of: "a") == .ready }
        #expect(asked.map(\.words) == ["tide", "tides"])
    }

    @Test func asksAgainWhenTheServerSaysLater() async throws {
        page.look(at: sight(["later"]))
        page.row("later", isSeen: true)
        try await time.pass(400)
        try await eventually { asked.count == 1 }
        try await Task.sleep(for: .milliseconds(300))
        #expect(page.state(of: "later") == .waiting)
        try await time.pass(5000)
        try await eventually { page.state(of: "later") == .ready }
        #expect(asked.count == 2)
    }

    @Test func aServerWithoutAnAnswerIsLeftAloneForAWhile() async throws {
        isAway = true
        page.look(at: sight(["a"]))
        page.row("a", isSeen: true)
        try await time.pass(400)
        try await eventually { asked.count == 1 }
        try await time.pass(29_000)
        #expect(asked.count == 1 && page.state(of: "a") == .waiting)
        isAway = false
        try await time.pass(1_000)
        try await eventually { page.state(of: "a") == .ready }
    }
}

struct ClipWordsTests {
    @Test func everyStateHasItsWords() {
        #expect(clipLabel(.ready, .idle, title: "Tide") == "Preview Tide")
        #expect(clipLabel(.waiting, .idle, title: "Tide") == "Preview Tide")
        #expect(clipLabel(.none, .idle, title: "Tide") == "No preview for Tide")
        for phase in [FfiClipPhase.starting, .busy, .playing] {
            #expect(clipLabel(.ready, phase, title: "Tide") == "Stop preview of Tide")
        }
        #expect(clipNotice("Tide (Deluxe)") == "Preview from another edition: Tide (Deluxe)")
    }
}
