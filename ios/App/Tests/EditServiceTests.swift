import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class EditServiceTests {
    private let core = FakeCore()
    private let library: LibraryStore
    private let edits: EditService
    private let defaults: UserDefaults
    private let name = "EditServiceTests-\(UUID().uuidString)"
    private var told: [String] = []
    private var song: FfiTrack { get throws { try #require(core.answers.songs.first { $0.id == "a" }) } }

    init() throws {
        core.answers.songs = [.fake("a"), .fake("b")]
        defaults = try #require(UserDefaults(suiteName: name))
        library = LibraryStore { [core] in core }
        weak var owner: EditServiceTests?
        edits = EditService(
            library: library, defaults: defaults, undoTime: .milliseconds(100), answerLimit: .milliseconds(200),
            tell: { owner?.told.append($0) }, core: { [core] in core })
        owner = self
    }

    isolated deinit { defaults.removePersistentDomain(forName: name) }

    private var changes: [String] {
        core.journal.all.filter { line in ["star", "unstar", "rate", "keep", "drop"].contains { line.hasPrefix("\($0) ") } }
    }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(core.journal.all) \(told)", sourceLocation: line)
    }

    private func makeDiscovery(isSeasonal: Bool = false) async {
        core.answers.songs[0].isDiscovery = true
        core.answers.songs[0].isSeasonal = isSeasonal
        core.answers.triage = [.fake("pick1", song: "a")]
        await edits.refresh()
    }

    // MARK: Hearts

    @Test func aHeartIsQueuedAndSent() async throws {
        let before = library.version
        await edits.setHeart(try song, true)
        try await eventually { core.journal.all == ["star a nil", "drain waiting"] }
        #expect(library.version > before && told.isEmpty && edits.question == nil)
    }

    @Test func aHeartShowsAtOnce() async throws {
        let song = try song
        let tap = Task { await edits.setHeart(song, true) }
        await Task.yield()
        try await eventually { edits.isHearted(song) }
        await tap.value
        // The list still holds the song as it was.
        #expect(edits.isHearted(song))
        await edits.refresh()
        #expect(try !edits.isHearted(song) && edits.isHearted(self.song))
    }

    @Test func theLastOfQuickTapsWins() async throws {
        let song = try song
        let taps = [true, false, true].map { on in Task { await edits.setHeart(song, on) } }
        for tap in taps { await tap.value }
        #expect(changes == ["star a nil", "unstar a nil", "star a nil"] && edits.isHearted(song))
    }

    @Test func aChangeThatCannotBeSavedSaysSo() async throws {
        core.answers.editErrors = [.Database(detail: ""), .Database(detail: "")]
        await edits.setHeart(try song, true)
        await edits.rate(try song, 4)
        #expect(told == ["Your change could not be saved.", "Your change could not be saved."])
        #expect(try !edits.isHearted(song) && edits.rating(of: song) == 0)
    }

    // MARK: Ratings

    @Test func ratingsAreQueuedAsGiven() async throws {
        core.answers.oneStar = false
        for stars in [5, 1, 0] {
            await edits.rate(try song, stars)
            #expect(edits.rating(of: try song) == stars)
        }
        #expect(changes == ["rate a 5 nil", "rate a 1 nil", "rate a 0 nil"])
        #expect(!core.journal.all.contains("ask one star"))
    }

    @Test(arguments: [true, nil] as [Bool?])
    func oneStarAsksUnlessTheRuleIsSurelyOff(rule: Bool?) async throws {
        core.answers.oneStar = rule
        await edits.rate(try song, 1)
        #expect(edits.question == .oneStar(try song, isCertain: rule == true) && changes.isEmpty)
        #expect(edits.rating(of: try song) == 0)
        await edits.answer(false)
        #expect(edits.question == nil && changes.isEmpty)

        await edits.rate(try song, 1)
        await edits.answer(true)
        #expect(edits.question == nil && changes == ["rate a 1 nil"])
    }

    @Test func asksTheServerForAnUnknownRule() async throws {
        core.answers.oneStarOnServer = false
        await edits.rate(try song, 1)
        #expect(edits.question == nil && changes == ["rate a 1 nil"])
    }

    @Test func waitsOnlyAMomentForTheRule() async throws {
        core.answers.oneStarHangs = true
        core.answers.oneStarOnServer = false
        let start = ContinuousClock.now
        await edits.rate(try song, 1)
        #expect(ContinuousClock.now - start < .seconds(2))
        #expect(edits.question == .oneStar(try song, isCertain: false) && changes.isEmpty)
    }

    // MARK: Refused changes

    @Test func tellsRefusedChangesOnceOnScreen() async throws {
        core.answers.refusedHearts = [RefusedHeart(songId: "a", title: "Song a", starred: true, reason: .gone)]
        edits.isOnScreen = false
        await edits.tellRefused()
        #expect(told.isEmpty)
        edits.isOnScreen = true
        let before = library.version
        await edits.tellRefused()
        await edits.tellRefused()
        #expect(told == ["Your server did not add “Song a” to your favorites."] && library.version > before)
    }

    @Test func manyRefusedChangesAreOneNotice() async throws {
        core.answers.refusedHearts = [RefusedHeart(songId: "a", title: "Song a", starred: true, reason: .refused)]
        core.answers.refusedRatings = [RefusedRating(songId: "b", title: "Song b", rating: 4, has: 2, reason: .newer)]
        core.answers.refusedDecisions = [
            FfiRefusedDecision(songId: "c", discoveryTrackId: "p", title: "Song c", artist: "Artist", waitsAgain: true)
        ]
        await edits.tellRefused()
        #expect(told == ["Your server did not accept 3 of your changes."])
    }

    // MARK: Discovery songs

    @Test func everyChangePassesTheDiscoveryID() async throws {
        await makeDiscovery()
        #expect(edits.pick(for: try song)?.id == "pick1")
        await edits.rate(try song, 1)
        #expect(edits.question == nil)
        await edits.keep(try song)
        #expect(try changes == ["rate a 1 pick1", "keep a pick1"] && edits.pick(for: song) == nil)
        #expect(told == ["“Song a” stays in your library."])
    }

    @Test func aDecidedSongPassesNoID() async throws {
        await makeDiscovery()
        core.answers.triage = [.fake("pick1", song: "a", status: "promoted")]
        await edits.rate(try song, 3)
        #expect(changes == ["rate a 3 nil"])
    }

    @Test(arguments: [false, true])
    func theFirstHeartExplainsThatItKeeps(isSeasonal: Bool) async throws {
        await makeDiscovery(isSeasonal: isSeasonal)
        let song = try song
        await edits.setHeart(song, true)
        #expect(edits.question == .keepsSong(song) && changes.isEmpty && !edits.isHearted(song))
        await edits.answer(false)
        await edits.setHeart(song, true)
        #expect(edits.question == .keepsSong(song))
        await edits.answer(true)
        #expect(changes == ["star a pick1"])
        // From now on, it is known.
        await edits.setHeart(song, true)
        #expect(edits.question == nil && changes.count == 2)
    }

    @Test func seasonalSongsHaveNoKeepOrDrop() async throws {
        await makeDiscovery(isSeasonal: true)
        #expect(edits.pick(for: try song) == nil)
    }

    @Test func dropWaitsForUndo() async throws {
        await makeDiscovery()
        var gone: [String] = []
        edits.onDropped = { gone.append($0) }
        edits.drop(try song)
        #expect(library.hidden == ["a"] && edits.dropped?.id == "a" && changes.isEmpty)
        try await eventually { changes == ["drop a pick1 false"] }
        try await eventually { library.hidden.isEmpty && gone == ["a"] }
        #expect(edits.dropped == nil)
    }

    @Test func undoSendsNothing() async throws {
        await makeDiscovery()
        edits.drop(try song)
        edits.undoDrop()
        #expect(library.hidden.isEmpty && edits.dropped == nil)
        try await Task.sleep(for: .milliseconds(200))
        #expect(changes.isEmpty)
    }

    @Test func leavingTheScreenSendsItOnce() async throws {
        await makeDiscovery()
        edits.drop(try song)
        await edits.sendDrop()
        #expect(changes == ["drop a pick1 false"])
        await edits.sendDrop()
        try await Task.sleep(for: .milliseconds(200))
        #expect(changes.count == 1)
    }

    @Test func aNewDropSendsTheOneBefore() async throws {
        core.answers.songs = [.fake("a", isDiscovery: true), .fake("b", isDiscovery: true)]
        core.answers.triage = [.fake("p1", song: "a"), .fake("p2", song: "b")]
        let songs = core.answers.songs
        edits.drop(songs[0])
        edits.drop(songs[1])
        #expect(edits.dropped?.id == "b" && library.hidden == ["a", "b"])
        try await eventually { changes == ["drop a p1 false"] }
        edits.undoDrop()
        try await eventually { library.hidden.isEmpty }
        #expect(core.answers.songs.map(\.id) == ["b"])
    }

    /// The app was closed while Undo was still offered.
    @Test func aDropIsNotSavedBeforeItIsSent() async throws {
        await makeDiscovery()
        let library = LibraryStore { [core] in core }
        do {
            let closed = EditService(library: library, defaults: defaults, undoTime: .seconds(60), tell: { _ in }) { [core] in core }
            closed.drop(try song)
        }
        await edits.refresh()
        await edits.sendDrop()
        #expect(changes.isEmpty && core.answers.songs.contains { $0.id == "a" })
    }

    @Test func aSongThatWasDecidedElsewhereIsNotDropped() async throws {
        await makeDiscovery()
        edits.drop(try song)
        core.answers.triage = [.fake("pick1", song: "a", status: "promoted")]
        await edits.sendDrop()
        #expect(changes.isEmpty && library.hidden.isEmpty && told == ["“Song a” no longer waits for a decision."])
    }

    @Test func aDropThatCannotBeSavedShowsTheSongAgain() async throws {
        await makeDiscovery()
        core.answers.editErrors = [.Database(detail: "")]
        edits.drop(try song)
        await edits.sendDrop()
        #expect(library.hidden.isEmpty && told == ["Your change could not be saved."])
    }

    // MARK: The songs to review

    @Test func aDroppedSongLeavesTheDeckUntilUndo() async throws {
        await makeDiscovery()
        #expect(edits.deck.map(\.id) == ["pick1"] && edits.deck.first?.song.id == "a")
        edits.drop(try song)
        #expect(edits.deck.isEmpty)
        edits.undoDrop()
        #expect(edits.deck.map(\.id) == ["pick1"] && changes.isEmpty)
    }

    @Test func favoriteAndKeepIsOneChangeWithoutAQuestion() async throws {
        await makeDiscovery()
        let song = try song
        await edits.favoriteAndKeep(song)
        #expect(changes == ["star a pick1"] && edits.question == nil && edits.isHearted(song))
        #expect(told == ["“\(song.title)” stays in your library."])
    }

    @Test func theDeckHasOnlySongsThatCanBeDecidedHere() async throws {
        core.answers.songs[0].isDiscovery = true
        core.answers.songs[1].isDiscovery = true
        core.answers.songs[1].isSeasonal = true
        core.answers.triage = [
            .fake("gone", song: "not-here"), .fake("none", song: nil), .fake("season", song: "b"), .fake("pick1", song: "a"),
        ]
        await edits.refresh()
        #expect(edits.deck.map(\.id) == ["pick1"])
    }

    @Test func theNextAccountDoesNotSeeTheSongsOfThisOne() async throws {
        await makeDiscovery()
        let song = try song
        await edits.setHeart(song, true)
        await edits.close()
        #expect(edits.deck.isEmpty && edits.pick(for: song) == nil && !edits.isHearted(song))
    }

    @Test func aSongDecidedElsewhereSendsNothing() async throws {
        await makeDiscovery()
        let song = try song
        core.answers.triage = [.fake("pick1", song: "a", status: "promoted")]
        await edits.favoriteAndKeep(song)
        #expect(changes.isEmpty && edits.deck.isEmpty && !edits.isHearted(song))
        #expect(told == ["“\(song.title)” no longer waits for a decision."])
    }
}
