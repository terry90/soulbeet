import Foundation
import SoulbeetCore
import Testing
import UIKit

@testable import Soulbeet

/// Where the pictures of the catalog come from, and how often they are asked for.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct CatalogCoversTests {
    private let core = FakeCore()
    private let world = World()

    @MainActor private final class World {
        var serves: Bool? = true
        var isOffline = false
    }

    private func makeCovers() -> CatalogCovers {
        let (core, world) = (core, world)
        return CatalogCovers(serves: { world.serves }, isOffline: { world.isOffline }, network: StubServer.configuration) { core }
    }

    private var asked: [String] { core.journal.all }
    private let picture = UIGraphicsImageRenderer(size: CGSize(width: 250, height: 250))
        .jpegData(withCompressionQuality: 0.5) { $0.fill(CGRect(x: 0, y: 0, width: 250, height: 250)) }

    @Test func soulbeetServesTheCoverOfARelease() {
        let covers = makeCovers()
        var song = FfiOnlineTrackMatch.fake("Tide")
        song.coverUrl = "https://example.com/a.jpg"
        // Of an older catalog, which knows no release.
        #expect(covers.source(of: song) == .address(URL(string: "https://example.com/a.jpg")!))
        song.releaseMbid = "r1"
        song.releaseGroupMbid = "g1"
        #expect(covers.source(of: song) == .release(id: "r1", group: "g1"))
        world.serves = false
        #expect(covers.source(of: song) == .address(URL(string: "https://example.com/a.jpg")!))
        song.coverUrl = "http://example.com/a.jpg"
        #expect(covers.source(of: song) == nil)
    }

    /// Otherwise the first pictures would come from another place than the next.
    @Test func waitsUntilTheServerSaidWhetherItHasCovers() {
        world.serves = nil
        var song = FfiOnlineTrackMatch.fake("Tide")
        song.coverUrl = "https://example.com/a.jpg"
        #expect(makeCovers().source(of: song) == nil)
    }

    @Test func theIDOfAnAlbumCanBeItsRelease() {
        let covers = makeCovers()
        var album = FfiOnlineAlbumMatch.fake("Morning", id: "r1")
        #expect(covers.source(of: album) == nil)
        album.provider = "musicbrainz"
        #expect(covers.source(of: album) == .release(id: "r1", group: nil))
        album.mbid = "r2"
        #expect(covers.source(of: album) == .release(id: "r2", group: nil))
    }

    @Test func oneRequestForAllRowsOfARelease() async throws {
        core.answers.catalogCovers["r1"] = .success(picture)
        let covers = makeCovers()
        #expect(covers.kept(.release(id: "r1", group: nil)) == nil)
        async let one = covers.image(.release(id: "r1", group: "g1"))
        async let two = covers.image(.release(id: "r1", group: nil))
        let found = await [one, two]
        #expect(found.allSatisfy { $0 != nil } && asked.count == 1)
        // There at once from now on.
        #expect(covers.kept(.release(id: "r1", group: nil)) != nil)
        _ = await covers.image(.release(id: "r1", group: nil))
        #expect(asked.count == 1)
    }

    @Test func aMissingCoverIsAskedForOnce() async {
        let covers = makeCovers()
        for _ in 1...2 { #expect(await covers.image(.release(id: "r1", group: "g1")) == nil) }
        #expect(asked == ["online cover r1 g1"])
        covers.close()
        _ = await covers.image(.release(id: "r1", group: nil))
        #expect(asked.count == 2)
    }

    @Test func anErrorIsNotTakenForAMissingCover() async {
        core.answers.catalogCovers["r1"] = .failure(.ServerHttp(status: 502, body: ""))
        let covers = makeCovers()
        #expect(await covers.image(.release(id: "r1", group: nil)) == nil)
        core.answers.catalogCovers["r1"] = .success(picture)
        #expect(await covers.image(.release(id: "r1", group: nil)) != nil)
    }

    @Test func whatIsNoPictureIsMissing() async {
        core.answers.catalogCovers["r1"] = .success(Data())
        let covers = makeCovers()
        for _ in 1...2 { #expect(await covers.image(.release(id: "r1", group: nil)) == nil) }
        #expect(asked.count == 1)
    }

    @Test func anAddressFollowsTheSameRules() async {
        let covers = makeCovers()
        let (gone, broken) = (StubServer(.init(status: 404)), StubServer(.init(status: 503)))
        for server in [gone, broken] {
            for _ in 1...2 { #expect(await covers.image(.address(server.url.appending(path: "a.jpg"))) == nil) }
        }
        #expect(gone.requests.count == 1 && broken.requests.count == 2)
        #expect(gone.requests[0].headers["Cookie"] == nil)
    }

    /// Four come at once. A row that left before its turn costs nothing.
    @Test func rowsThatLeaveAskForNothing() async throws {
        for number in 1...8 { core.answers.catalogCovers["r\(number)"] = .success(picture) }
        core.answers.holdsCatalogCovers = true
        let covers = makeCovers()
        let rows = (1...8).map { number in Task { await covers.image(.release(id: "r\(number)", group: nil)) } }
        try await eventually { asked.count == 4 }
        for row in rows[4..<7] { row.cancel() }
        try await Task.sleep(for: .milliseconds(50))
        core.answers.holdsCatalogCovers = false
        #expect(await rows[7].value != nil)
        for row in rows { _ = await row.value }
        #expect(asked.sorted() == ["r1", "r2", "r3", "r4", "r8"].map { "online cover \($0) nil" })
    }

    @Test func oneRowThatLeavesTakesNothingFromAnother() async throws {
        core.answers.catalogCovers["r1"] = .success(picture)
        core.answers.holdsCatalogCovers = true
        let covers = makeCovers()
        let (leaves, stays) = (
            Task { await covers.image(.release(id: "r1", group: nil)) }, Task { await covers.image(.release(id: "r1", group: nil)) }
        )
        try await eventually { asked.count == 1 }
        leaves.cancel()
        try await Task.sleep(for: .milliseconds(50))
        core.answers.holdsCatalogCovers = false
        #expect(await stays.value != nil && asked.count == 1)
    }

    @Test func aRowThatComesBackAsksAgain() async throws {
        core.answers.catalogCovers["r1"] = .success(picture)
        core.answers.holdsCatalogCovers = true
        let covers = makeCovers()
        let first = Task { await covers.image(.release(id: "r1", group: nil)) }
        try await eventually { asked.count == 1 }
        first.cancel()
        try await Task.sleep(for: .milliseconds(50))
        let second = Task { await covers.image(.release(id: "r1", group: nil)) }
        try await eventually { asked.count == 2 }
        core.answers.holdsCatalogCovers = false
        #expect(await second.value != nil)
    }

    @Test func offlineAsksNothing() async {
        core.answers.catalogCovers["r1"] = .success(picture)
        world.isOffline = true
        let covers = makeCovers()
        #expect(await covers.image(.release(id: "r1", group: nil)) == nil && asked.isEmpty)
        world.isOffline = false
        #expect(await covers.image(.release(id: "r1", group: nil)) != nil)
    }

    @Test func nothingStaysForAnotherAccount() async throws {
        core.answers.catalogCovers["r1"] = .success(picture)
        core.answers.holdsCatalogCovers = true
        let covers = makeCovers()
        let late = Task { await covers.image(.release(id: "r1", group: nil)) }
        try await eventually { asked.count == 1 }
        covers.close()
        core.answers.holdsCatalogCovers = false
        #expect(await late.value == nil && covers.kept(.release(id: "r1", group: nil)) == nil)
    }
}
