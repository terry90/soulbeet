import Foundation
import SoulbeetCore
import Testing
import UIKit

@testable import Soulbeet

@MainActor
struct ArtworkStoreTests {
    private let core = FakeCore()
    private let folder = FileManager.default.temporaryDirectory.appending(path: "ArtworkStoreTests-\(UUID().uuidString)")

    private func cover(_ side: CGFloat) throws -> String {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        let file = folder.appending(path: "\(Int(side)).jpg")
        try UIGraphicsImageRenderer(size: CGSize(width: side, height: side), format: format)
            .jpegData(withCompressionQuality: 0.5) { $0.fill(CGRect(x: 0, y: 0, width: side, height: side)) }
            .write(to: file)
        return file.path
    }

    @Test func asksForOneSizeAndOnlyOnce() async throws {
        core.answers.covers = ["c": try cover(600)]
        let artwork = ArtworkStore { [core] in core }
        let small = await artwork.image(id: "c", points: 50, scale: 3)
        let again = await artwork.image(id: "c", points: 50, scale: 3)
        #expect(small != nil && small === again)
        #expect(core.journal.all == ["cover c 600"])
    }

    @Test func sharesARequestThatIsAlreadyRunning() async throws {
        core.answers.covers = ["c": try cover(600)]
        let artwork = ArtworkStore { [core] in core }
        async let one = artwork.image(id: "c", points: 50, scale: 1)
        async let two = artwork.image(id: "c", points: 300, scale: 1)
        let found = await [one, two]
        #expect(found.allSatisfy { $0 != nil })
        #expect(core.journal.all == ["cover c 600"])
    }

    @Test func shrinksLargeFiles() async throws {
        core.answers.covers = ["c": try cover(3000)]
        let artwork = ArtworkStore { [core] in core }
        let image = try #require(await artwork.image(id: "c", points: 100, scale: 2))
        #expect(image.size.width * image.scale == 200)
    }

    @Test func fetchesAtMostFourAtOnce() async throws {
        let file = try cover(100)
        core.answers.covers = Dictionary(uniqueKeysWithValues: (0..<20).map { ("\($0)", file) })
        core.answers.holdsCovers = true
        let artwork = ArtworkStore { [core] in core }
        let all = (0..<20).map { id in Task { await artwork.image(id: "\(id)", points: 50, scale: 1) } }
        while core.journal.all.count < 4 { try await Task.sleep(for: .milliseconds(5)) }
        try await Task.sleep(for: .milliseconds(50))
        #expect(core.journal.all.count == 4)
        core.answers.holdsCovers = false
        var found = 0
        for task in all where await task.value != nil { found += 1 }
        #expect(found == 20 && core.mostCoversAtOnce == 4)
    }

    @Test func triesAMissingCoverAgainOnlyAfterASync() async throws {
        let artwork = ArtworkStore { [core] in core }
        let first = await artwork.image(id: "c", points: 50, scale: 1)
        _ = await artwork.image(id: "c", points: 50, scale: 1)
        #expect(first == nil && core.journal.all == ["cover c 600"])
        core.answers.covers = ["c": try cover(100)]
        artwork.librarySynced()
        let second = await artwork.image(id: "c", points: 50, scale: 1)
        #expect(second != nil)
    }

    @Test func savesTheCoversOfASongAndItsAlbum() async throws {
        var song = FfiTrack.fake("a", album: "x")
        song.coverArtId = "song"
        core.answers.albums = [.fake("x", cover: "album")]
        core.answers.covers = ["album": try cover(100)]
        let artwork = ArtworkStore { [core] in core }
        // One that fails does not stop the other.
        await artwork.keepCovers(of: song, from: LibraryStore { [core] in core })
        #expect(core.journal.all == ["cover song 600", "cover album 600"])
    }

    @Test func noCoverAsksNothing() async {
        let image = await ArtworkStore { [core] in core }.image(id: nil, points: 50, scale: 1)
        #expect(image == nil && core.journal.all.isEmpty)
    }
}
