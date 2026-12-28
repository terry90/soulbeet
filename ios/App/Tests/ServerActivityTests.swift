import Foundation
import Testing

@testable import Soulbeet

/// As the server's code writes them.
enum ServerExamples {
    static let imports = """
        [{"id":"i1","user_id":"u1","target_folder_id":"f","target_path":"/music/alice","source_path":"/srv/private/Old CDs/","mode":"copy",
        "status":"running","total_units":40,"total_files":400,"completed_units":10,"imported_units":7,"needs_decision_units":1,
        "skipped_units":2,"failed_units":0,"already_indexed_files":3,"origin":"ui","error":null,"created_at":"2026-12-24 10:00:00",
        "updated_at":"2026-12-24 10:00:00","finished_at":null},
        {"id":"i2","user_id":"u1","target_folder_id":"f","target_path":"/music/alice","source_path":"/srv/B","mode":"move",
        "status":"resting","total_units":1,"total_files":1,"completed_units":1,"imported_units":1,"needs_decision_units":0,
        "skipped_units":0,"failed_units":0,"already_indexed_files":0,"origin":"mcp","error":"/srv/B is gone","created_at":"",
        "updated_at":"","finished_at":null}]
        """
    static let jobs = """
        [{"job_id":"j1","batch_id":"b","artist":"Static Harbor","title":"Kestrel","state":"needs_source_choice",
        "candidates":[{"candidate_index":0,"source":"x","label":"y","quality":"z","is_lossy":true}]},
        {"job_id":"j2","batch_id":"b","artist":"Static Harbor","title":"Under Glass","state":"downloading"},
        {"job_id":"j3","batch_id":"b","artist":"Static Harbor","title":"Echo","state":"failed","error":"/srv/secret"}]
        """
    static let upgrades = """
        [{"id":"a1","user_id":"u1","folder_id":"f","navidrome_song_id":null,"artist":"Static Harbor","title":"Kestrel","album":null,
        "recording_mbid":null,"original_codec":"opus","original_backend":"ytdlp","trigger_reason":"star","status":"searching",
        "job_id":null,"attempts":1,"last_error":null,"created_at":"","updated_at":""},
        {"id":"a2","user_id":"u1","folder_id":"f","navidrome_song_id":null,"artist":"Night Owls","title":"Echo","album":null,
        "recording_mbid":null,"original_codec":"mp3","original_backend":"ytdlp","trigger_reason":"odd","status":"skipped_already_lossless",
        "job_id":null,"attempts":1,"last_error":"/srv","created_at":"","updated_at":""}]
        """
    static func shares(_ ids: [Int], next: String?) -> String {
        let entries = ids.map {
            """
            {"id":"s\($0)","batch_id":"b","sender_user_id":"\($0 % 2 == 0 ? "u1" : "u2")","sender_username":"\($0 % 2 == 0 ? "alice" : "bob")",
            "recipient_user_id":"u3","recipient_username":"carol","source_song_id":"x","target_song_id":null,"source_path":"/a",
            "target_path":"/b","artist":"Static Harbor","album":"Paper Harbor","title":"Song \($0)","link_mode":"hardlink","origin":"ui",
            "created_at":"2026-12-20 10:00:00"}
            """
        }
        return #"{"entries":[\#(entries.joined(separator: ","))],"next_cursor":\#(next.map { "\"\($0)\"" } ?? "null")}"#
    }
    static let deletions = """
        [{"id":"d1","song_id":"x","title":"Kopper","artist":"Morning Tide","album":"Tide","path":"/srv/secret","rating":1,
        "reason":"disliked","created_at":"2026-12-20T10:00:00Z","origin":"auto","client":null},
        {"id":"d2","song_id":"y","title":"Echo","artist":"Night Owls","album":"","path":null,"rating":null,"reason":"replaced",
        "created_at":"2026-12-20T10:00:00Z","origin":"mcp","client":"claude.ai"}]
        """
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ServerActivityTests {
    private func start() async throws -> (ServerBench, ServerActivity) {
        let bench = try await ServerBench()
        bench.replies["/api/library-import/batches"] = ServerExamples.imports
        bench.replies["/api/playlists/import/jobs"] = ServerExamples.jobs
        bench.replies["/api/archival-upgrades"] = ServerExamples.upgrades
        bench.replies["/api/shares/history"] = ServerExamples.shares([1, 2], next: "50")
        bench.replies["/api/navidrome/deletion-history"] = ServerExamples.deletions
        return (bench, ServerActivity(reader: bench.reader))
    }

    @Test func readsImports() async throws {
        let (_, activity) = try await start()
        await activity.load(.imports)
        let imports = try #require(activity.imports.rows)
        // Only the name of the folder, not where it is.
        #expect(imports.map(\.sourcePath.name) == ["Old CDs", "B"])
        #expect(imports.map(\.status) == [.running, .other])
        #expect(importText(imports[0]) == "Running · 10 of 40")
        #expect(importCounts(imports[0]) == "7 imported · 1 needs attention · 2 skipped · 3 files already in your library")
        #expect(importText(imports[1]) == "")
        let jobs = try #require(activity.playlistImports.rows)
        #expect(jobs.map { playlistImportText($0.state) } == ["Needs a source", "Downloading", "Failed"])
        #expect(activity.isWorking(.imports) && activity.imports.failure == nil)
    }

    @Test func readsUpgrades() async throws {
        let (bench, activity) = try await start()
        await activity.load(.upgrades)
        let upgrades = try #require(activity.upgrades.rows)
        #expect(upgrades.map(upgradeDetail) == ["Static Harbor · OPUS to FLAC · Favorite", "Night Owls · MP3 to FLAC"])
        #expect(upgrades.map { upgradeText($0.status) } == ["Searching", "Already lossless"])
        #expect(activity.isWorking(.upgrades))
        #expect(bench.server.requests.map { $0.url.path() } == ["/api/archival-upgrades"])
    }

    @Test func readsSharesAndDeletions() async throws {
        let (_, activity) = try await start()
        await activity.load(.history)
        let shares = try #require(activity.shares.rows)
        #expect(shares.map { shareText($0, userID: "u1") } == ["From bob", "To carol"])
        #expect(activity.deletions.rows?.map(deletionText) == ["Deleted", "Replaced via claude.ai"])
        #expect(!activity.isWorking(.history))
    }

    @Test func loadsTheNextPageOfShares() async throws {
        let (bench, activity) = try await start()
        await activity.load(.history)
        #expect(activity.hasMoreShares)
        // One came in the meantime, so the last of the first page is on the second one, too.
        bench.replies["/api/shares/history"] = ServerExamples.shares([2, 3], next: nil)
        await activity.loadMoreShares()
        #expect(activity.shares.rows?.map(\.id) == ["s1", "s2", "s3"] && !activity.hasMoreShares)
        let queries = bench.server.requests.filter { $0.url.path() == "/api/shares/history" }.map { $0.url.query() ?? "" }
        #expect(queries.map { $0.contains("offset=50") } == [false, true] && queries.allSatisfy { $0.contains("direction=all") })
    }

    @Test func asksForOneDirection() async throws {
        let (bench, activity) = try await start()
        await activity.load(.history)
        bench.replies["/api/shares/history"] = ServerExamples.shares([1], next: nil)
        await activity.show(.incoming)
        #expect(activity.direction == .incoming && activity.shares.rows?.map(\.id) == ["s1"])
        #expect(bench.server.requests.last?.url.query()?.contains("direction=incoming") == true)
    }

    @Test func oneFailureKeepsWhatWasThere() async throws {
        let (bench, activity) = try await start()
        await activity.load(.imports)
        bench.replies.set("/api/library-import/batches", .init(status: 500))
        await activity.load(.imports)
        #expect(activity.imports.rows?.count == 2 && activity.imports.failure == "The server answered with error 500.")
        #expect(activity.playlistImports.failure == nil)
    }

    @Test func forgetsTheOldAccount() async throws {
        let (_, activity) = try await start()
        await activity.load(.upgrades)
        let late = Task { await activity.load(.imports) }
        await Task.yield()
        activity.close()
        await late.value
        #expect(activity.imports.rows == nil && activity.upgrades.rows == nil && activity.imports.failure == nil)
    }
}
