import Foundation
import Testing

@testable import Soulbeet

final class DownloadStorageTests {
    private let root = FileManager.default.temporaryDirectory.appending(path: "DownloadStorageTests-\(UUID().uuidString)")
    private let folder: URL
    private let songs: URL
    private let storage: DownloadStorage

    init() throws {
        folder = root.appending(path: "Audio")
        songs = URL(filePath: "../Songs", directoryHint: .isDirectory, relativeTo: root.appending(path: "Caches", directoryHint: .isDirectory))
        for name in ["Audio", "Caches", "Songs"] {
            try FileManager.default.createDirectory(at: root.appending(path: name), withIntermediateDirectories: true)
        }
        storage = DownloadStorage(folder: folder, songs: songs)
    }

    deinit { try? FileManager.default.removeItem(at: root) }

    /// As 0.6.5 and earlier left it.
    private func earlierSong(bytes: Int, format: String = "flac") throws -> String {
        let name = "\(UUID().uuidString).\(format)"
        try Data(count: bytes).write(to: folder.appending(path: name))
        return "content://soulbeet-ios/\(name)"
    }

    @Test func findsAnEarlierSongAfterTheFolderMoves() throws {
        let address = try earlierSong(bytes: 1_000)
        let new = root.appending(path: "Moved")
        try FileManager.default.moveItem(at: folder, to: new)
        let moved = DownloadStorage(folder: new, songs: songs)
        #expect(moved.sizes(uris: [address]) == [1_000])
        #expect(moved.fileURL(for: address)?.deletingLastPathComponent().path == new.path)
        #expect(storage.sizes(uris: [address]) == [-1])
    }

    @Test func findsASongTheCoreWrote() throws {
        #expect(storage.destination() == nil)
        #expect(storage.fileURL(for: "../Songs/a.1.flac")?.path == root.appending(path: "Songs/a.1.flac").standardizedFileURL.path)
    }

    @Test func reportsAndRemovesEarlierSongs() throws {
        let missing = "content://soulbeet-ios/\(UUID().uuidString).flac"
        let address = try earlierSong(bytes: 5, format: "m4a")
        #expect(storage.sizes(uris: [address, missing]) == [5, -1])
        #expect(storage.remove(uri: address) && storage.remove(uri: missing))
        #expect(storage.sizes(uris: [address]) == [-1])
    }

    /// An earlier version was stopped in the middle of a copy.
    @Test func clearsUnfinishedCopiesAtTheStart() throws {
        let address = try earlierSong(bytes: 5)
        try Data(count: 9).write(to: folder.appending(path: "\(UUID().uuidString).partial"))
        let restarted = DownloadStorage(folder: folder, songs: songs)
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).count == 1)
        #expect(restarted.sizes(uris: [address]) == [5])
    }

    @Test func tellsHowMuchOfEachSongIsHere() throws {
        #expect(storage.unfinishedSongs().isEmpty)
        for (name, bytes) in [("a.1.part", 7), ("b_5f1.2.part", 9), ("c.3.flac", 11)] {
            try Data(count: bytes).write(to: songs.appending(path: name))
        }
        #expect(storage.unfinishedSongs() == ["a": 7, DownloadStorage.partName(of: "b_1"): 9])
        #expect(DownloadStorage.partName(of: "A-9/é\n") == "A-9_2f_c3_a9_0a")
    }

    @Test(arguments: [
        "content://soulbeet-ios/../secret.mp3", "content://soulbeet-ios/a/b.mp3",
        "content://soulbeet-ios/%2e%2e%2fsecret.mp3", "content://soulbeet-ios/.hidden",
        "content://other/a.mp3", "file:///etc/hosts", "content://soulbeet-ios/", "content://soulbeet-ios/..",
        "../secret.mp3", "../Songs/../secret.mp3", "../Songs/..", "/etc/hosts", "secret.mp3", "",
    ])
    func refusesAddressesOutsideTheFolders(address: String) throws {
        let secret = root.appending(path: "secret.mp3")
        try Data(count: 3).write(to: secret)
        #expect(storage.fileURL(for: address) == nil)
        #expect(storage.sizes(uris: [address]) == [-2])
        #expect(storage.remove(uri: address) == false)
        #expect(FileManager.default.fileExists(atPath: secret.path))
    }
}
