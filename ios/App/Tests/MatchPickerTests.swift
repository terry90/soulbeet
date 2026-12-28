import SoulbeetCore
import Testing
@testable import Soulbeet

/// Which release a finished download is.
@MainActor
struct MatchPickerTests {
    private let core = FakeCore()
    private let picker: MatchPicker

    init() {
        core.answers.matches["a"] = .fake()
        picker = MatchPicker(item: "a") { [core] in core }
    }

    private let second = FfiImportChoice.candidate(dataSource: "MusicBrainz", id: "Second")

    @Test func choosesNothingByItself() async {
        await picker.load()
        #expect(picker.choices?.candidates.count == 2 && picker.picked == nil && picker.failure == nil)
    }

    @Test func sendsTheChoiceWithItsJob() async throws {
        await picker.load()
        picker.picked = try #require(picker.choices?.candidates.last)
        #expect(await picker.importPicked())
        #expect(core.journal.all.last == "import a \(second) job1")
    }

    @Test func twoTapsImportOnce() async throws {
        await picker.load()
        picker.picked = picker.choices?.candidates.last
        core.answers.holdsMatches = true
        let first = Task { await picker.importPicked() }
        try await eventually { picker.isSending }
        #expect(await picker.importPicked() == false)
        core.answers.holdsMatches = false
        #expect(await first.value)
        #expect(core.journal.all.count { $0.hasPrefix("import") } == 1)
    }

    /// The matches were those of another import.
    @Test func aChangedDownloadLoadsItsMatchesAgain() async throws {
        await picker.load()
        picker.picked = picker.choices?.candidates.last
        core.answers.matchErrors = [.TransferRefused(reason: .changed, gone: false)]
        core.answers.matches["a"] = .fake(job: "job2", titles: ["Third"])
        #expect(await picker.importPicked() == false)
        #expect(picker.choices?.job == "job2" && picker.picked == nil && !picker.isGone)
        #expect(picker.failure == "This download changed in the meantime. Choose again.")
    }

    @Test func leavesWhenNothingIsKept() async {
        await picker.load()
        picker.picked = picker.choices?.candidates.last
        core.answers.matchErrors = [.TransferRefused(reason: .filesGone, gone: true)]
        #expect(await picker.importPicked() == false)
        #expect(picker.isGone)
        #expect(picker.failure == "The downloaded files are gone or have changed. Download the music again.")
    }

    @Test func saysWhyThereAreNoMatches() async {
        core.answers.matches = [:]
        await picker.load()
        #expect(picker.choices == nil && picker.failure == "The server answered with error 500." && !picker.isLoading)
        core.answers.matches["a"] = .fake()
        await picker.load()
        #expect(picker.choices != nil && picker.failure == nil)
    }

    @Test(arguments: [
        (FfiTransferRefusal.movedOn, "This download may already be finished, or handled on another device."),
        (.changed, "This download changed in the meantime. Choose again."),
        (.filesGone, "The downloaded files are gone or have changed. Download the music again."),
        (.matchUnusable, "That release does not fit. Choose another match."),
        (.linkUnusable, "That link does not fit. A track needs a MusicBrainz recording, an album a release."),
        (.inputUnusable, "Check what you entered and try again."),
        (.sourceGone, "This source is no longer available. Search again."), (.other, "It did not work. Try again."),
    ])
    func hasWordsForEveryRefusal(reason: FfiTransferRefusal, words: String) {
        #expect(plainText(FfiError.TransferRefused(reason: reason, gone: false)) == words)
    }

    @Test func describesAMatch() {
        var match = FfiMatchCandidate.fake("Morning")
        match.year = 2021
        match.country = "GB"
        match.disambig = "deluxe edition"
        match.tracks = FfiTrackFit(matched: 12, total: 14, extraFiles: 1)
        #expect(matchFacts(match, .album) == ["Artist", "2021", "GB", "deluxe edition", "12 of 14 tracks match", "1 file left behind"])
        match.album = "Tides"
        match.lengthSecs = 185
        #expect(matchFacts(match, .track) == ["Artist", "Tides", "2021", "GB", "deluxe edition", "3:05"])
    }
}
