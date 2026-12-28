import Foundation
import Testing

import SoulbeetCore

@Test func opensAnEmptyDatabaseAndCloses() async throws {
    let folder = FileManager.default.temporaryDirectory
        .appending(path: "SoulbeetCoreTests-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }

    let core = try await SoulbeetCoreHandle.open(config: .offlineTest(in: folder))

    #expect(try await core.hasSynced() == false)
    #expect(try await core.listAlbums(artistId: nil).isEmpty)
    #expect(FileManager.default.fileExists(atPath: folder.appending(path: "library.sqlite").path))
    try await core.shutdown()
}

extension FfiClientConfig {
    /// A core without a server that keeps everything in `folder`.
    static func offlineTest(in folder: URL) -> FfiClientConfig {
        FfiClientConfig(
            dbPath: folder.appending(path: "library.sqlite").path,
            cacheDir: folder.appending(path: "cache").path,
            coverArtDir: folder.appending(path: "artwork").path,
            soulbeetBaseUrl: nil,
            soulbeetAuth: .none,
            navidrome: nil,
            deviceId: "test-device",
            deviceName: "Test",
            platform: .android,
            offlineOnly: true,
            cachePolicy: FfiCachePolicy(
                maxBytes: 4_294_967_296,
                coverArtMaxBytes: 268_435_456,
                wifiOnlyAutoCache: true,
                prefetchQueueCount: 0,
                autoPinStarred: false,
                autoPinWeeklyRadar: false,
                autoPinActiveSeasonal: false,
                autoPinDriveMix: false
            )
        )
    }
}
