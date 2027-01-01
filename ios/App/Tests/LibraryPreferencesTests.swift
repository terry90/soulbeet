import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct LibraryPreferencesTests {
    private let core = FakeCore()
    private let preferences: LibraryPreferences

    init() { preferences = LibraryPreferences { [core] in core } }

    @Test func readsWhatTheServerSays() async {
        #expect(preferences.isOn(.shares) == nil && preferences.isOn(.wordTiming) == nil)
        await preferences.load()
        #expect(preferences.isOn(.shares) == true && preferences.isOn(.wordTiming) == false && !preferences.isMissing)
        #expect(core.journal.all == ["ask preferences"])
    }

    /// Older servers do not look for word timing.
    @Test func knowsWhatTheServerDoesNotOffer() async {
        core.answers.preferences?.lrclibWordTiming = nil
        await preferences.load()
        #expect(preferences.isOn(.shares) == true && preferences.isOn(.wordTiming) == nil && !preferences.offersWordTiming)
    }

    @Test(arguments: [(LibraryPreferences.Choice.shares, false, "accept shares false"), (.wordTiming, true, "word timing true")])
    func savesForTheAccount(choice: LibraryPreferences.Choice, on: Bool, sent: String) async throws {
        await preferences.load()
        core.answers.holdsPreferences = true
        async let saved: Void = preferences.set(choice, on)
        while core.journal.all.last != sent { try await Task.sleep(for: .milliseconds(5)) }
        // It shows at once, and nothing else can be changed until then.
        #expect(preferences.isOn(choice) == on && preferences.saving == choice)
        await preferences.set(choice, !on)
        core.answers.holdsPreferences = false
        await saved
        #expect(preferences.isOn(choice) == on && preferences.saving == nil && preferences.notSaved == nil)
        #expect(core.journal.all == ["ask preferences", sent])
    }

    /// The switch must show what the server really does.
    @Test func goesBackWhenSavingFails() async {
        await preferences.load()
        core.answers.saveError = .Http(detail: "")
        await preferences.set(.shares, false)
        #expect(preferences.isOn(.shares) == true && preferences.notSaved == .shares && preferences.saving == nil)
        core.answers.saveError = nil
        await preferences.set(.shares, false)
        #expect(preferences.isOn(.shares) == false && preferences.notSaved == nil)
    }

    /// The server has the change, and only its answer got lost.
    @Test(arguments: [(LibraryPreferences.Choice.shares, false), (.wordTiming, true)])
    func aLostAnswerIsLookedUp(choice: LibraryPreferences.Choice, on: Bool) async {
        await preferences.load()
        (core.answers.saveError, core.answers.savesAnyway) = (.Http(detail: ""), true)
        await preferences.set(choice, on)
        #expect(preferences.isOn(choice) == on && preferences.notSaved == nil && preferences.saving == nil && !preferences.isMissing)
    }

    /// Then nobody knows what the server has, and the page must not claim anything.
    @Test(arguments: [(LibraryPreferences.Choice.shares, false), (.wordTiming, true)])
    func withoutAnyAnswerItIsNotKnown(choice: LibraryPreferences.Choice, on: Bool) async {
        await preferences.load()
        core.answers.preferenceError = .Http(detail: "")
        await preferences.set(choice, on)
        #expect(preferences.isOn(choice) == nil && preferences.isMissing && preferences.notSaved == nil && preferences.saving == nil)
        // Its place on the page stays.
        #expect(preferences.offersWordTiming)
        core.answers.preferenceError = nil
        await preferences.load()
        #expect(preferences.isOn(choice) == !on && !preferences.isMissing)
    }

    /// Before the first look there is nothing to worry about.
    @Test func isNotUnsureBeforeTheFirstLook() async {
        #expect(!preferences.isUnsure(.oneStar))
        core.answers.preferenceError = .Http(detail: "")
        await preferences.load()
        #expect(preferences.isUnsure(.oneStar))
        preferences.close()
        #expect(!preferences.isUnsure(.oneStar))
    }

    @Test(arguments: [true, false]) func savesWhetherOneStarDeletes(on: Bool) async {
        core.answers.oneStarRead = !on
        await preferences.load()
        #expect(preferences.isOn(.oneStar) == !on)
        await preferences.set(.oneStar, on)
        #expect(preferences.isOn(.oneStar) == on && preferences.notSaved == nil)
        #expect(core.journal.all == ["ask preferences", "one star deletes \(on)"])
    }

    @Test func tellsARefusedOneStarChange() async {
        core.answers.oneStarRead = false
        await preferences.load()
        core.answers.oneStarRefusal = (.ServerHttp(status: 403, body: ""), false)
        await preferences.set(.oneStar, true)
        #expect(preferences.isOn(.oneStar) == false && preferences.notSaved == .oneStar)
    }

    /// The answer got lost, so the server may delete songs or not. Neither may be claimed.
    @Test func doesNotGuessWhetherOneStarDeletes() async {
        core.answers.oneStarRead = false
        await preferences.load()
        core.answers.oneStarRefusal = (.Http(detail: ""), nil)
        await preferences.set(.oneStar, true)
        #expect(preferences.isOn(.oneStar) == nil && preferences.notSaved == nil && preferences.isUnsure(.oneStar))
        core.answers.oneStarRead = true
        await preferences.load()
        #expect(preferences.isOn(.oneStar) == true && !preferences.isUnsure(.oneStar))
    }

    @Test func aFailedLookCanBeRepeated() async {
        core.answers.preferenceError = .Http(detail: "")
        await preferences.load()
        #expect(preferences.isMissing && preferences.isOn(.shares) == nil)
        core.answers.preferenceError = nil
        await preferences.load()
        #expect(!preferences.isMissing && preferences.isOn(.shares) == true)
    }

    @Test func changesNothingBeforeItKnows() async {
        await preferences.set(.shares, false)
        #expect(core.journal.all.isEmpty)
    }

    /// An answer for one account says nothing about the next one.
    @Test func forgetsTheAccount() async throws {
        core.answers.holdsPreferences = true
        async let asked: Void = preferences.load()
        while core.journal.all.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        preferences.close()
        core.answers.holdsPreferences = false
        await asked
        #expect(preferences.isOn(.shares) == nil && !preferences.isMissing)
    }
}
