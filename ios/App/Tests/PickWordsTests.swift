import Foundation
import SoulbeetCore
import Testing
@testable import Soulbeet

struct PickWordsTests {
    @Test(arguments: [
        (FfiPickHeading.needsSource, UInt32(3), UInt32(1), "3 queued, 1 needs a source"),
        (.needsSource, 0, 2, "2 need a source"), (.needsSource, 0, 1, "1 needs a source"),
        (.notSent, 3, 2, "3 queued, 2 not sent"), (.notSent, 0, 1, "1 not sent"),
        (.notConfirmed, 1, 2, "1 queued, 2 not confirmed"), (.notConfirmed, 0, 2, "2 not confirmed"),
        (.nothingQueued, 0, 0, "Nothing was queued"),
    ])
    func saysWhatCameOfIt(heading: FfiPickHeading, queued: UInt32, songs: UInt32, words: String) {
        #expect(resultHeading(.fake(heading, queued: queued, songs: songs)) == words)
    }

    /// A file that somebody shares by itself comes without the name of an album.
    @Test func namesEveryCard() {
        #expect(cardTitle(.fake("Morning")) == "Morning")
        #expect(cardTitle(.fake("", songs: [.fake("Tide")])) == "Tide")
        #expect(cardTitle(.fake(" ", songs: [.fake("Tide"), .fake("Shore")])) == "2 tracks")
    }

    @Test(arguments: [
        (FfiPickWhy.notShared, "Tide is no longer shared.", "These 3 songs are no longer shared."),
        (.busy, "The source of Tide is busy.", "The source of these 3 songs is busy."),
        (.mayBeOnItsWay, "Tide may be on its way. Check Transfers before you send it again.",
         "These 3 songs may be on their way. Check Transfers before you send them again."),
        (.neverArrived, "Tide did not reach the server. You can send it again.",
         "These 3 songs did not reach the server. You can send them again."),
        (.code(code: "backend_unreachable"), "Tide: Could not reach the download backend.",
         "3 songs: Could not reach the download backend."),
        (.code(code: "new_code"), "Tide: Could not queue the download with the backend.",
         "3 songs: Could not queue the download with the backend."),
    ])
    func saysWhy(why: FfiPickWhy, one: String, several: String) {
        func text(_ title: String?, _ songs: UInt32) -> String {
            resultReasons(.fake(.notSent, reasons: [FfiPickReason(why: why, title: title, songs: songs, wait: nil)]))
        }
        #expect(text("Tide", 1) == one && text(nil, 3) == several)
    }

    @Test(arguments: [
        (UInt32(1), "Try again in 1 second."), (90, "Try again in 90 seconds."), (91, "Try again in 2 minutes."),
        (180, "Try again in 3 minutes."),
    ])
    func saysHowLongToWait(seconds: UInt32, words: String) {
        let result = FfiPickResult.fake(.notSent, reasons: [FfiPickReason(why: .busy, title: "Tide", songs: 1, wait: seconds)])
        #expect(resultReasons(result) == "The source of Tide is busy. " + words)
        // A screen reader would say it anew each second.
        #expect(resultReasons(result, withWait: false) == "The source of Tide is busy.")
    }

    @Test func saysWhyNobodyAnswered() {
        func words(_ why: FfiPickNoAnswer, _ leftOut: FfiPickLeftOut? = nil) -> String {
            var view = FfiPickView.fake()
            view.leftOut = leftOut
            let words = noAnswerWords(view, why)
            return words.title + " | " + words.text
        }
        #expect(words(.noneOn, .noneOn) == "No source is switched on | An admin can switch one on in the server’s settings.")
        #expect(words(.noneFits, .noDirectSearch)
            == "No source can do this search | No enabled download source supports direct search.")
        #expect(words(.timedOut) == "Sources took too long | Try again, or come back later.")
        #expect(words(.failed) == "Couldn’t reach the sources | Try again, or come back later.")
    }

    @Test func saysThatNothingWasFound() {
        var view = FfiPickView.fake()
        #expect(nothingFoundWords(view).title == "No results found" && nothingFoundWords(view).text == nil)
        view.leftOut = .lossy
        #expect(nothingFoundWords(view).text?.hasPrefix("Your download quality choice on the Soulbeet website") == true)
        view.otherSource = FfiPickMissing(title: "Tide", songs: 1, othersQueued: 4)
        #expect(nothingFoundWords(view).title == "No other source has this song")
        #expect(nothingFoundWords(view).text == "The other 4 songs are queued.")
        #expect(forSongs(view.otherSource!) == "For Tide")
        #expect(forSongs(FfiPickMissing(title: nil, songs: 3, othersQueued: 0)) == "For 3 songs")
    }

    @Test func countsTheSources() {
        var view = FfiPickView.fake(cards: [.fake("One")])
        #expect(sourcesLine(view) == "1 source")
        view.sources = 50
        view.unavailable = [FfiPickService(id: "a", name: "Soulseek", sources: 0)]
        #expect(sourcesLine(view) == "50 sources · Soulseek is unavailable")
        view.unavailable.append(FfiPickService(id: "b", name: "Other", sources: 0))
        #expect(sourcesLine(view) == "50 sources · 2 services are unavailable")
    }

    @Test func describesASource() {
        #expect(sourceFacts(.fake("Morning")) == ["FLAC 24/96", "2 GB", "6.1 MB/s", "Free slot"])
        #expect(sourceFacts(.fake("Morning", quality: "", expected: 14, freeSlot: false, queue: 3))
            == ["2/14 tracks", "2 GB", "6.1 MB/s", "Queue: 3"])
        #expect(sourceFacts(.fake("Morning", expected: 2, freeSlot: nil)).first == "FLAC 24/96")
    }

    @Test(arguments: [
        (FfiPickQueued(queued: 1, alreadyRunning: 0, album: "Morning", services: [], transfers: []), "Queued 1 track for download."),
        (FfiPickQueued(queued: 2, alreadyRunning: 1, album: nil, services: [], transfers: []),
         "Queued 2 tracks for download. Track is already downloading."),
        (FfiPickQueued(queued: 0, alreadyRunning: 3, album: nil, services: [], transfers: []), "3 tracks are already downloading."),
        (FfiPickQueued(queued: 2, alreadyRunning: 0, album: "Morning", services: ["A", "B"], transfers: []),
         "Queued “Morning” (2 tracks) for download. Sources: A, B."),
    ])
    func saysWhatIsQueued(done: FfiPickQueued, words: String) {
        #expect(queuedText(done) == words)
    }

    @Test func saysWhatBecameOfASong() {
        #expect(songAnswer(.open) == nil && songAnswer(.ticked) == nil && songAnswer(.queued) == "Queued")
        #expect(songAnswer(.notConfirmed) == "Couldn’t confirm" && songAnswer(.busy) == "Busy")
    }
}
