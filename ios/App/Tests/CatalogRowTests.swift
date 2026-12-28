import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct CatalogRowTests {
    @Test(arguments: [
        (CatalogSlot.get, true, "Download and play Zombie"), (.get, false, "Download Zombie"),
        (.getting(percent: 40, isOld: false), true, "Downloading Zombie, 40%"),
        (.getting(percent: 40, isOld: true), true, "Downloading Zombie"),
        (.getting(percent: nil, isOld: false), false, "Downloading Zombie"),
        (.choose, true, "Choose a source for Zombie"), (.failed("No"), true, "Try again to download Zombie"),
        (.inTransfers(needsAttention: true), true, "View transfer of Zombie"), (.ready, true, "Play Zombie"),
    ])
    func theSlotSaysWhatItDoes(slot: CatalogSlot, isSong: Bool, words: String) {
        #expect(slotLabel(slot, title: "Zombie", isSong: isSong) == words)
    }

    @Test(arguments: [
        (CatalogSlot.get, nil), (.ready, nil), (.getting(percent: nil, isOld: true), nil),
        (.getting(percent: 7, isOld: false), "Downloading"), (.getting(percent: 7, isOld: true), "Last update · 7%"),
        (.choose, "Choose a source"), (.failed("The source went offline"), "The source went offline"),
        (.failed(nil), "Couldn’t download"), (.inTransfers(needsAttention: true), "Needs attention"),
        (.inTransfers(needsAttention: false), "Imported"),
    ] as [(CatalogSlot, String?)])
    func theLineSaysWhatHappens(slot: CatalogSlot, words: String?) { #expect(slotNote(slot) == words) }

    /// Play may come under the finger that pressed the cloud a second time.
    @Test func aTapRightAfterAChangeDoesNothing() {
        let changed = Date(timeIntervalSince1970: 1_000)
        #expect(isTooSoonToPress(changedAt: changed, now: changed.addingTimeInterval(0.2)))
        #expect(!isTooSoonToPress(changedAt: changed, now: changed.addingTimeInterval(0.31)))
        #expect(CatalogSlot.getting(percent: 1, isOld: false).kind == CatalogSlot.getting(percent: 90, isOld: true).kind)
        #expect(CatalogSlot.get.kind != CatalogSlot.ready.kind)
    }

    @Test func picturesOnlyOverHTTPS() {
        #expect(pictureURL("https://example.com/a.jpg")?.host() == "example.com")
        for address in ["http://example.com/a.jpg", "file:///a.jpg", "/a.jpg", "", nil] { #expect(pictureURL(address) == nil) }
    }

    @Test(arguments: [
        (1, "1 fan"), (999, "999 fans"), (1_000, "1K fans"), (438_312, "438.3K fans"), (12_345_678, "12.3M fans"),
        (999_999, "1M fans"),
    ] as [(UInt64, String)])
    func fansAsOnTheWebsite(count: UInt64, words: String) {
        #expect(fansText(count, locale: Locale(identifier: "en_US")) == words)
        #expect(fansText(0) == nil && fansText(nil) == nil)
    }

    @Test func releasesAsOnTheWebsite() {
        var album = FfiOnlineAlbumMatch.fake("Morning")
        album.releaseDate = "2021-03-04"
        album.releaseTypes = ["album", "live"]
        album.trackCount = 14
        #expect(releaseFacts(album) == ["2021", "Album", "Live"])
        #expect(ReleaseKind(album) == .albums)
        album.releaseTypes = ["EP"]
        #expect(ReleaseKind(album) == .eps)
        album.releaseTypes = ["Single", "Remix"]
        #expect(ReleaseKind(album) == .singles)
        album.releaseDate = nil
        album.releaseTypes = []
        #expect(releaseFacts(album).isEmpty && ReleaseKind(album) == .albums)
    }

    @Test(arguments: [
        (FfiCatalogWhy.timedOut, "Catalog took too long", "Try “tide” again or search another source."),
        (.failed, "Couldn’t reach the catalog", "Try “tide” again or search another source."),
        (.nothing, "No catalog matches", "Check “tide” or search another source."),
        (.allOwned, "Already in your library", "The catalog has nothing else for “tide”."),
        (.otherTab, "No albums in the catalog", "There are other matches for “tide”."),
        (.signedOut, "Your session has ended", "Sign in again to search the catalog."),
    ])
    func saysWhyThereIsNothing(why: FfiCatalogWhy, title: String, text: String) {
        let words = catalogWords(.fake(why), tab: .albums)
        #expect(words.title == title && words.text == text)
    }

    @Test func aSongKnowsItsAlbum() throws {
        var song = FfiOnlineTrackMatch.fake("Tide")
        song.albumId = "deezer:9"
        song.year = 2021
        let album = try #require(song.onlineAlbum)
        #expect(album.id == "deezer:9" && album.title == "Album" && album.artist == "Artist" && album.releaseDate == "2021")
        #expect(album.nameKey != nil && album.trackCount == nil)
        song.albumId = " "
        #expect(song.onlineAlbum == nil)
    }
}
