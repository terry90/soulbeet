import Foundation
import SQLite3
import SoulbeetCore
import Testing

@testable import Soulbeet

/// With the real core, without a connection.
@Suite(.timeLimit(.minutes(1)))
struct CoreStoreTests {
    private let folder = URL.temporaryDirectory.appending(path: "CoreStoreTests-\(UUID().uuidString)")
    private var store: CoreStore {
        CoreStore(
            data: folder.appending(path: "Soulbeet"), artwork: folder.appending(path: "Artwork"),
            songs: folder.appending(path: "Soulbeet/Cache"))
    }
    private let session = SavedSession(
        account: Account(server: URL(string: "https://music.invalid")!, userID: "u1", username: "alice"),
        token: "abc", renewedAt: .now, isLeaving: false)

    @Test func opensClosesAndDeletesTheLibrary() async throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        for _ in 1...2 {
            let core = try await store.open(session)
            #expect(try await core.listOfflineTracks().isEmpty)
            #expect(try await core.outboxSummary().pendingCount == 0)
            try await core.shutdown()
        }
        let library = store.data.appending(path: "library.sqlite")
        #expect(FileManager.default.fileExists(atPath: library.path))
        #expect(try store.data.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup == true)

        try store.deleteEverything()
        #expect(!FileManager.default.fileExists(atPath: store.data.path))
        #expect(!FileManager.default.fileExists(atPath: store.artwork.path))
        try store.deleteEverything()
    }

    /// Up to 0.6.2 there was another limit to choose, and it may still be saved. It must not come back by itself.
    @Test(arguments: [(nil, UInt64(Int64.max)), ("storageLimit", UInt64(Int64.max)), ("musicLimit", 2_000_000_000)] as [(String?, UInt64)])
    func opensWithTheChosenLimit(key: String?, limit: UInt64) async throws {
        let name = folder.lastPathComponent
        defer {
            try? FileManager.default.removeItem(at: folder)
            UserDefaults().removePersistentDomain(forName: name)
        }
        if let key { UserDefaults(suiteName: name)?.set(key == "musicLimit" ? 2 : 2_147_483_648, forKey: key) }
        var store = store
        store.settings = name
        let core = try await store.open(session)
        #expect(try await core.cachePolicy().maxBytes == limit)
        try await core.shutdown()
    }

    /// The switch for seasonal mixes is a download without songs, so it has to last like the others.
    @Test func keepsTheSwitchForSeasonalMixes() async throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        let core = try await store.open(session)
        #expect(try await core.pin(target: .seasonalMixes).isEmpty)
        try await core.shutdown()
        let next = try await store.open(session)
        #expect(try await next.listPinnedTargets().map(\.target) == [.seasonalMixes])
        #expect(try await next.pendingManualPinTracks(target: .seasonalMixes).missing.isEmpty)
        try await next.shutdown()
    }

    @Test func opensWithOfflineOnly() async throws {
        let name = folder.lastPathComponent
        defer {
            try? FileManager.default.removeItem(at: folder)
            UserDefaults().removePersistentDomain(forName: name)
        }
        UserDefaults(suiteName: name)?.set(true, forKey: "offlineOnly")
        var store = store
        store.settings = name
        let core = try await store.open(session)
        // Refused before anything is sent: the server's address does not exist, and that would be another error.
        await #expect(throws: FfiError.Offline(detail: "bootstrap disabled in offline_only mode")) {
            _ = try await core.fetchBootstrap()
        }
        try await core.shutdown()
    }

    /// What the app relies on: the core changes the library on the phone before it reaches the server.
    @Test(arguments: [true, false])
    func aDiscoverySongIsKeptOrDroppedAtOnce(keeps: Bool) async throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        try await store.open(session).shutdown()
        var database: OpaquePointer?
        try #require(sqlite3_open(store.data.appending(path: "library.sqlite").path, &database) == SQLITE_OK)
        // Closing does not wait for every background task of the core. The core itself waits as long.
        sqlite3_busy_timeout(database, 5_000)
        let rows = """
            INSERT INTO tracks (id, title, artist_name, album_name, is_discovery, updated_at)
            VALUES ('a', 'Song', 'Artist', 'Album', 1, 0);
            INSERT INTO discovery_tracks (id, song_id, artist, title, status, updated_at)
            VALUES ('pick', 'a', 'Artist', 'Song', 'pending', 0);
            """
        let result = sqlite3_exec(database, rows, nil, nil, nil)
        #expect(result == SQLITE_OK, "\(result)")
        sqlite3_close(database)

        let core = try await store.open(session)
        #expect(try await core.getTracksByIds(ids: ["a"]).first?.isDiscovery == true)
        #expect(try await core.listDiscoveryTriage(pendingOnly: true).map(\.id) == ["pick"])
        _ = try await core.enqueueMutation(
            mutation: keeps
                ? .star(songId: "a", discoveryTrackId: "pick")
                : .drop(songId: "a", discoveryTrackId: "pick", confirmDelete: false))
        let song = try await core.getTracksByIds(ids: ["a"]).first
        #expect(keeps ? song?.isDiscovery == false && song?.starred == true : song == nil)
        #expect(try await core.outboxSummary().pendingCount == 1)
        #expect(core.oneStarDeletion() == nil)
        try await core.shutdown()
    }

    /// iOS moves the app's folder with every update.
    @Test func findsCoversAfterTheFolderMoved() async throws {
        let files = FileManager.default
        let workingFolder = files.currentDirectoryPath
        defer {
            files.changeCurrentDirectoryPath(workingFolder)
            try? files.removeItem(at: folder)
        }
        func store(in place: URL) -> CoreStore {
            CoreStore(
                data: place.appending(path: "Soulbeet"),
                artwork: URL(filePath: "Artwork", directoryHint: .isDirectory, relativeTo: place),
                songs: place.appending(path: "Soulbeet/Cache"))
        }
        let old = folder.appending(path: "old", directoryHint: .isDirectory)
        let new = folder.appending(path: "new", directoryHint: .isDirectory)
        try files.createDirectory(at: old.appending(path: "Artwork"), withIntermediateDirectories: true)
        try Data("cover".utf8).write(to: old.appending(path: "Artwork/x.jpg"))
        #expect(files.changeCurrentDirectoryPath(old.path))
        try await store(in: old).open(session).shutdown()
        var database: OpaquePointer?
        try #require(sqlite3_open(old.appending(path: "Soulbeet/library.sqlite").path, &database) == SQLITE_OK)
        // Closing does not wait for every background task of the core.
        sqlite3_busy_timeout(database, 5_000)
        let row = """
            INSERT INTO cover_art_cache
            (cover_art_id, local_path, content_type, size_bytes, downloaded_at, last_accessed_at)
            VALUES ('c', 'Artwork/x.jpg', 'image/jpeg', 5, 0, 0);
            """
        let result = sqlite3_exec(database, row, nil, nil, nil)
        #expect(result == SQLITE_OK, "\(result)")
        sqlite3_close(database)

        try files.moveItem(at: old, to: new)
        #expect(files.changeCurrentDirectoryPath(new.path))
        let core = try await store(in: new).open(session)
        let found = try await core.getOrFetchCoverArt(coverArtId: "c", size: 600)
        #expect(try Data(contentsOf: URL(filePath: found)) == Data("cover".utf8))
        try await core.shutdown()
    }

    /// What the app relies on: the core frees the file of a removed heart only when something is pinned again.
    @Test func aRemovedHeartFreesItsFileAfterPinningAgain() async throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        try await store.open(session).shutdown()
        let library = store.data.appending(path: "library.sqlite")
        func change(_ sql: String) throws {
            var database: OpaquePointer?
            try #require(sqlite3_open(library.path, &database) == SQLITE_OK)
            defer { sqlite3_close(database) }
            sqlite3_busy_timeout(database, 2000)
            try #require(sqlite3_exec(database, sql, nil, nil, nil) == SQLITE_OK, "\(String(cString: sqlite3_errmsg(database)))")
        }
        try FileManager.default.createDirectory(at: store.data.appending(path: "Audio"), withIntermediateDirectories: true)
        for (id, album) in [("a", "x"), ("b", "y"), ("c", "x")] {
            let file = "\(UUID().uuidString).mp3"
            try Data("song".utf8).write(to: store.data.appending(path: "Audio/\(file)"))
            try change("""
                INSERT INTO tracks (id, title, artist_name, album_id, album_name, starred, updated_at)
                VALUES ('\(id)', '\(id)', 'Artist', '\(album)', '\(album)', \(id == "c" ? 0 : 1), 0);
                INSERT INTO offline_downloads
                (track_id, local_path, format, size_bytes, pinned, downloaded_at, last_accessed_at)
                VALUES ('\(id)', 'content://soulbeet-ios/\(file)', 'mp3', 4, 0, 0, 0);
                """)
        }
        let core = try await store.open(session)
        _ = try await core.pin(target: .album(id: "x"))
        _ = try await core.pin(target: .starred)
        _ = try await core.clearUnpinnedCache()
        #expect(try await Set(core.listOfflineTracks().map(\.trackId)) == ["a", "b", "c"])
        // Both hearts go. The album still keeps "a".
        try change("UPDATE tracks SET starred = 0;")
        _ = try await core.pin(target: .starred)
        _ = try await core.clearUnpinnedCache()
        #expect(try await Set(core.listOfflineTracks().map(\.trackId)) == ["a", "c"])
        try await core.shutdown()
    }

    /// The app relies on both: the core loads several songs at the same time, and finds them after iOS moved the app's folder.
    @Test func loadsSeveralSongsAtOnceAndFindsThemAfterTheFolderMoved() async throws {
        let files = FileManager.default
        let workingFolder = files.currentDirectoryPath
        defer {
            files.changeCurrentDirectoryPath(workingFolder)
            try? files.removeItem(at: folder)
        }
        func store(in place: URL) -> CoreStore {
            CoreStore(
                data: place.appending(path: "Soulbeet"), artwork: place.appending(path: "Artwork"),
                songs: URL(
                    filePath: "../Soulbeet/Cache", directoryHint: .isDirectory,
                    relativeTo: place.appending(path: "Caches", directoryHint: .isDirectory)))
        }
        let old = folder.appending(path: "old", directoryHint: .isDirectory)
        let new = folder.appending(path: "new", directoryHint: .isDirectory)
        try files.createDirectory(at: old.appending(path: "Caches"), withIntermediateDirectories: true)
        #expect(files.changeCurrentDirectoryPath(old.appending(path: "Caches").path))
        try await store(in: old).open(session).shutdown()
        var database: OpaquePointer?
        try #require(sqlite3_open(old.appending(path: "Soulbeet/library.sqlite").path, &database) == SQLITE_OK)
        sqlite3_busy_timeout(database, 5_000)
        let ids = ["a", "b_1", "c"]
        for id in ids {
            let row = "INSERT INTO tracks (id, title, artist_name, album_name, updated_at) VALUES ('\(id)', 'T', 'A', 'B', 0);"
            #expect(sqlite3_exec(database, row, nil, nil, nil) == SQLITE_OK)
        }
        sqlite3_close(database)

        let server = try await MusicServer()
        let core = try await store(in: old).open(session)
        try await (core as? SoulbeetCoreHandle)?.setNavidromeCredentials(creds: server.credentials)
        for id in ids { _ = try await core.pin(target: .track(id: id)) }
        try await withThrowingTaskGroup(of: Void.self) { group in
            for id in ids {
                group.addTask { _ = try await core.downloadTrack(trackId: id, profile: .losslessFlac, pinned: false, pinSource: nil) }
            }
            for _ in 0..<200 where server.openCount < ids.count { try await Task.sleep(for: .milliseconds(20)) }
            #expect(server.openCount == ids.count)
            let half = Int64(MusicServer.song.count / 2)
            let expected = Dictionary(uniqueKeysWithValues: ids.map { (DownloadStorage.partName(of: $0), half) })
            let storage = store(in: old).storage
            for _ in 0..<100 where storage.unfinishedSongs() != expected { try await Task.sleep(for: .milliseconds(20)) }
            #expect(storage.unfinishedSongs() == expected)
            server.finish()
            try await group.waitForAll()
        }
        #expect(try await Set(core.listOfflineTracks().map(\.trackId)) == Set(ids))
        try await core.shutdown()

        try files.moveItem(at: old, to: new)
        #expect(files.changeCurrentDirectoryPath(new.appending(path: "Caches").path))
        let moved = try await store(in: new).open(session)
        for id in ids {
            let source = try await moved.resolvePlaybackSourceWithOffline(trackId: id, profile: .losslessFlac, offlineOnly: true)
            guard case .localFile(let path, _, _) = source else { return #expect(Bool(false), "\(source)") }
            let file = try #require(store(in: new).storage.fileURL(for: path))
            #expect(try Data(contentsOf: file) == MusicServer.song)
        }
        try await moved.shutdown()
    }

    /// Signing out does not wait for songs that load. The next account's library is in a folder with the same name.
    @Test func aSongThatArrivesAfterSigningOutLeavesNothingBehind() async throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        let server = try await MusicServer()
        let core = try await store.open(session)
        try await (core as? SoulbeetCoreHandle)?.setNavidromeCredentials(creds: server.credentials)
        let late = Task { try await core.downloadTrack(trackId: "a", profile: .losslessFlac, pinned: false, pinSource: nil) }
        let storage = store.storage
        for _ in 0..<200 where storage.unfinishedSongs().isEmpty { try await Task.sleep(for: .milliseconds(20)) }
        #expect(storage.unfinishedSongs().count == 1)
        try await core.shutdown()
        try store.deleteEverything()
        let next = try await store.open(session)
        server.finish()
        await #expect(throws: FfiError.self) { _ = try await late.value }
        #expect(try await next.listOfflineTracks().isEmpty)
        #expect((try? FileManager.default.contentsOfDirectory(atPath: store.songs.path)) ?? [] == [])
        try await next.shutdown()
    }

    @Test func theAppKeepsRelativePathsForCoversAndSongs() {
        let songs = CoreStore().songs
        #expect(songs.relativePath == "../Application Support/Soulbeet/Cache")
        #expect(songs.standardizedFileURL.path == CoreStore().data.appending(path: "Cache").standardizedFileURL.path)
        #expect(CoreStore().artwork.relativePath == "Artwork")
        #expect(CoreStore().artwork.absoluteURL.path == URL.cachesDirectory.appending(path: "Artwork").path)
    }

    @Test func keepsADamagedLibrary() async throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        try FileManager.default.createDirectory(at: store.data, withIntermediateDirectories: true)
        let library = store.data.appending(path: "library.sqlite")
        let damaged = Data(repeating: 7, count: 8192)
        try damaged.write(to: library)
        await #expect(throws: (any Error).self) { _ = try await store.open(session) }
        #expect(try Data(contentsOf: library) == damaged)
    }
}
