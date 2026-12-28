import Foundation
import Testing

@testable import Soulbeet

@MainActor
struct PickedLyricsTests {
    private let folder = URL.temporaryDirectory.appending(path: "PickedLyrics-\(UUID().uuidString)", directoryHint: .isDirectory)
    private var file: URL { folder.appending(path: "lyrics.json") }

    private func withFolder(_ work: () throws -> Void) throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        try work()
    }

    @Test func staysAfterARestart() throws {
        try withFolder {
            let picked = PickedLyrics(file: file)
            #expect(picked["a"] == nil)
            try picked.set("low water", for: "a")
            try picked.set("slow light", for: "b")
            #expect(PickedLyrics(file: file)["a"] == "low water")
            try picked.set(nil, for: "a")
            let next = PickedLyrics(file: file)
            #expect(next["a"] == nil && next["b"] == "slow light")
        }
    }

    @Test func aDamagedFileCountsAsEmpty() throws {
        try withFolder {
            try Data("{\"a\":".utf8).write(to: file)
            let picked = PickedLyrics(file: file)
            #expect(picked["a"] == nil)
            try picked.set("low water", for: "a")
            #expect(PickedLyrics(file: file)["a"] == "low water")
        }
    }

    @Test func whatIsNotSavedIsNotShown() {
        let picked = PickedLyrics(file: file)
        #expect(throws: (any Error).self) { try picked.set("low water", for: "a") }
        #expect(picked["a"] == nil)
    }

    @Test func signingOutDeletesThem() throws {
        try withFolder {
            var store = CoreStore()
            store.data = folder
            store.artwork = folder.appending(path: "Artwork")
            #expect(store.lyrics == file)
            let picked = PickedLyrics(file: store.lyrics)
            try picked.set("low water", for: "a")
            try store.deleteEverything()
            picked.close()
            #expect(picked["a"] == nil && !FileManager.default.fileExists(atPath: file.path))
        }
    }
}
