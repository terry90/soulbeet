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

    @Test(arguments: [(PlayDisc.Sign.play, "Play Zombie"), (.pause, "Pause Zombie"), (.loading, "Pause Zombie")])
    func whatPlaysCanBePaused(sign: PlayDisc.Sign, words: String) {
        #expect(slotLabel(.ready, title: "Zombie", isSong: true, sign: sign) == words)
        #expect(slotLabel(.get, title: "Zombie", isSong: false, sign: sign) == "Download Zombie")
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

    @Test func addressesOnlyOverHTTPS() {
        #expect(secureURL("https://example.com/a.jpg")?.host() == "example.com")
        for address in ["http://example.com/a.jpg", "file:///a.jpg", "/a.jpg", "", nil] { #expect(secureURL(address) == nil) }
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

    @Test func eachDiscHasItsOwnNumbers() {
        func song(_ title: String, _ disc: UInt32?, _ position: UInt32?) -> FfiOnlineTrackMatch {
            var song = FfiOnlineTrackMatch.fake(title)
            (song.disc, song.position) = (disc, position)
            return song
        }
        let discs = albumDiscs([song("A", 1, 1), song("B", 1, 3), song("C", 2, 1), song("D", 2, nil)])
        #expect(discs.map(\.id) == [1, 2] && discs.map { $0.songs.map(\.number) } == [[1, 3], [1, 2]])
        #expect(discs[1].songs.map(\.song.title) == ["C", "D"])
        // An older catalog knows no discs.
        #expect(albumDiscs([song("A", nil, nil), song("B", nil, nil)]).map { $0.songs.map(\.number) } == [[1, 2]])
        #expect(albumDiscs([]).isEmpty)
    }

    private let english = Locale(identifier: "en_US")

    @Test(arguments: [
        ("2009", "2009"), ("2009-05", "May 2009"), ("2009-05-10", "May 10, 2009"), ("2009-13-01", "2009"), ("0000", nil), ("", nil),
        ("soon", nil),
    ] as [(String, String?)])
    func aDateSaysWhatIsKnown(date: String, words: String?) { #expect(releaseDay(date, locale: english) == words) }

    @Test func anEditionSaysWhatItIs() {
        var album = FfiOnlineAlbumMatch.fake("Morning")
        album.releaseDate = "2009-05-10"
        (album.edition, album.format, album.country) = ("2009 remaster", "2xCD", "XW")
        #expect(editionFacts(album, locale: english) == ["2009 remaster", "2xCD", "Worldwide", "May 10, 2009"])
        album.releaseDate = "2009"
        (album.edition, album.format, album.country) = (nil, " ", "GB")
        #expect(editionFacts(album, locale: english) == ["United Kingdom"])
    }

    /// Two of the same year need the day, and two of the same day the barcode.
    @Test func editionsCanBeToldApart() {
        func edition(_ id: String, _ date: String?, _ barcode: String?) -> Edition {
            Edition(
                id: id, title: "Morning", year: "2009", country: "GB", disambiguation: nil, format: "CD", trackCount: 12, date: date,
                barcode: barcode)
        }
        let lines = editionLines(
            [edition("a", "2009-05-10", "001"), edition("b", "2009-06-01", "002"), edition("c", "2009-06-01", "003"), edition("d", nil, "004")],
            locale: english)
        #expect(
            lines == [
                "May 10, 2009 · United Kingdom · CD · 12 tracks", "Jun 1, 2009 · United Kingdom · CD · 12 tracks · Barcode 002",
                "Jun 1, 2009 · United Kingdom · CD · 12 tracks · Barcode 003", "2009 · United Kingdom · CD · 12 tracks",
            ])
    }

    /// A row that others join above it stays the same row.
    @Test func rowsKeepTheirNames() {
        #expect(named(["a", "b", "a"], by: \.self).map(\.id) == ["a", "b", "a 1"])
        #expect(named(["a", "b", "a", "c"], by: \.self).map(\.id) == ["a", "b", "a 1", "c"])
    }
}
