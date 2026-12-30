import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// As the server's code writes them.
enum ImportExamples {
    static func failure(_ code: String, _ stage: String = "import", _ message: String = "It said no") -> String {
        #"{"code":"\#(code)","stage":"\#(stage)","message":"\#(message)","cause":null,"retry":"same_source_later","retry_after_seconds":null,"user_action":null}"#
    }

    static func batch(_ id: String = "i1", status: String = "completed", mode: String = "register_as_is", failed: Int = 2, open: Int = 1) -> String {
        """
        {"id":"\(id)","user_id":"u1","target_folder_id":"f","target_path":"/music/alice","source_path":"/srv/private/Old CDs","mode":"\(mode)",
        "status":"\(status)","total_units":40,"total_files":400,"completed_units":40,"imported_units":37,"needs_decision_units":\(open),
        "skipped_units":0,"failed_units":\(failed),"already_indexed_files":0,"origin":"ui","error":null,"created_at":"2026-12-24 10:00:00",
        "updated_at":"2026-12-24 10:00:00","finished_at":null}
        """
    }

    static func item(_ id: String, _ status: String, _ name: String, failure: String = "null") -> String {
        """
        {"id":"\(id)","batch_id":"i1","seq":1,"source_path":"/srv/private/Old CDs/Paper Harbor/\(name)","display_name":"\(name)","is_album_dir":false,
        "file_count":1,"status":"\(status)","skip_kind":null,"failure":\(failure),"choices":null,"updated_at":""}
        """
    }

    static func detail(_ items: [String], mode: String = "register_as_is") -> String {
        #"{"batch":\#(batch(mode: mode)),"items":[\#(items.joined(separator: ","))],"total_matching_items":\#(items.count)}"#
    }

    static let scan = """
        {"source_path":"/music/alice","target_path":"/music/alice","in_place":true,"total_units":5,"album_units":3,"singleton_units":2,
        "total_files":40,"already_indexed_files":12,"sample_units":[],"enrich_total_units":9,"enrich_album_units":7,
        "enrich_singleton_units":2,"enrich_total_files":52}
        """
    static let otherScan = """
        {"source_path":"/srv/new","target_path":"/music/alice","in_place":false,"total_units":1,"album_units":1,"singleton_units":0,
        "total_files":9,"already_indexed_files":0,"sample_units":[]}
        """
    static let jobs = """
        [{"job_id":"j1","batch_id":"b","artist":"Static Harbor","title":"Under Glass","state":"done"},
        {"job_id":"j2","batch_id":"b","artist":"Static Harbor","title":"Kestrel","state":"downloading"},
        {"job_id":"j3","batch_id":"b","artist":"Static Harbor","title":"Echo","state":"failed","error":"/srv/secret",
        "failure":\(failure("search_no_results", "source_search"))},
        {"job_id":"j4","batch_id":"b","artist":"Night Owls","title":"Lanterns","state":"dismissed"},
        {"job_id":"j5","batch_id":"b","artist":"Night Owls","title":"Slow Tide","state":"cancelled"},
        {"job_id":"j6","batch_id":"b","artist":"Night Owls","title":"North Pier","state":"needs_source_choice",
        "candidates":[{"candidate_index":2,"source":"soulseek","label":"North Pier","quality":"FLAC","is_lossy":false}]}]
        """
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ImportActionsTests {
    private func start() async throws -> (ServerBench, ServerActivity, ImportActions) {
        let bench = try await ServerBench()
        bench.replies["/api/library-import/batches"] = "[\(ImportExamples.batch())]"
        bench.replies["/api/playlists/import/jobs"] = ImportExamples.jobs
        let activity = ServerActivity(reader: bench.reader)
        await activity.load(.imports)
        let server = ImportServer(reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection))
        return (bench, activity, ImportActions(server: server, activity: activity))
    }

    private func sent(_ bench: ServerBench, to path: String) -> [NSDictionary] {
        bench.server.requests.filter { $0.url.path() == path && $0.method == "POST" }.compactMap { $0.json as NSDictionary? }
    }

    private func job(_ id: String, in activity: ServerActivity) throws -> PlaylistImport {
        try #require(activity.playlistImports.rows?.first { $0.id == id })
    }

    /// What needs the listener comes first, and what was taken off the list is not on it.
    @Test func songsThatNeedSomethingComeFirst() async throws {
        let (_, activity, _) = try await start()
        #expect(activity.playlistSongs?.map(\.id) == ["j6", "j3", "j2", "j1", "j5"])
        #expect(activity.playlistHistory == 2)
        #expect(try playlistImportText(job("j3", in: activity)) == "Failed · No source has this song")
        #expect(try playlistImportText(job("j2", in: activity)) == "Downloading")
    }

    @Test func aFailedSongIsTriedAgain() async throws {
        let (bench, activity, actions) = try await start()
        bench.replies["/api/playlists/import/jobs/retry"] = "null"
        bench.replies["/api/playlists/import/jobs"] = ImportExamples.jobs.replacing(#""state":"failed""#, with: #""state":"queued""#)
        await actions.tryAgain(try job("j3", in: activity))
        #expect(sent(bench, to: "/api/playlists/import/jobs/retry") == [["job_id": "j3"]])
        #expect(try job("j3", in: activity).state == .queued && actions.failures.isEmpty && actions.busy.isEmpty)
    }

    @Test func aFailedSongIsTakenOffTheList() async throws {
        let (bench, activity, actions) = try await start()
        bench.replies["/api/playlists/import/jobs/dismiss"] = "true"
        await actions.remove(try job("j3", in: activity))
        #expect(sent(bench, to: "/api/playlists/import/jobs/dismiss") == [["job_id": "j3"]])
    }

    @Test func aSourceIsChosenOrTheSongLeftOut() async throws {
        let (bench, activity, actions) = try await start()
        bench.replies["/api/playlists/import/jobs/resolve"] = "null"
        let song = try job("j6", in: activity)
        await actions.choose(try #require(song.candidates?.first), for: song)
        await actions.choose(nil, for: song)
        #expect(sent(bench, to: "/api/playlists/import/jobs/resolve") == [
            ["job_id": "j6", "candidate_index": 2], ["job_id": "j6", "candidate_index": NSNull()],
        ])
    }

    @Test func finishedSongsAreCleared() async throws {
        let (bench, _, actions) = try await start()
        bench.replies["/api/playlists/import/jobs/clear-finished"] = "2"
        await actions.clearHistory()
        #expect(sent(bench, to: "/api/playlists/import/jobs/clear-finished").count == 1 && actions.failures.isEmpty)
    }

    /// The reason stands at the song. Nothing is sent a second time.
    @Test func aRefusalIsSaidAtTheSong() async throws {
        let (bench, activity, actions) = try await start()
        bench.replies.set("/api/playlists/import/jobs/retry", StubServer.Reply.refusal("job_not_found"))
        await actions.tryAgain(try job("j3", in: activity))
        #expect(actions.failures["j3"] != nil && actions.busy.isEmpty)
        #expect(sent(bench, to: "/api/playlists/import/jobs/retry").count == 1)
    }

    // MARK: Files on the server

    @Test func readsWhatFailedInAnImport() async throws {
        let (bench, activity, actions) = try await start()
        let path = "/api/library-import/batches/i1"
        bench.replies[path] = ImportExamples.detail([
            ImportExamples.item("a", "failed", "01 Kestrel.flac", failure: ImportExamples.failure("import_target_unwritable")),
            ImportExamples.item("b", "failed", "02 Echo.flac", failure: ImportExamples.failure("import_files_gone")),
        ])
        let item = try #require(activity.imports.rows?.first)
        await actions.loadSongs(of: item)
        let songs = try #require(actions.songs[item.id]?.rows)
        #expect(songs.map(\.id) == ["a", "b"])
        #expect(songs.map(importReason) == ["The library folder is not writable", "The files are no longer there."])
        #expect(songs.map { importSteps($0, in: item.mode) } == [[.tryAgain, .remove], [.remove]])
        // From the folder of the import on. What is above it is nobody's business.
        #expect(item.sourcePath.inside(songs[0].sourcePath) == "Paper Harbor/01 Kestrel.flac")
        let queries = bench.server.requests.filter { $0.url.path() == path }.compactMap { $0.url.query() }.sorted()
        #expect(queries == ["limit=100&status=failed", "limit=100&status=needs_decision"])
    }

    @Test func aSongWithoutAMatchKeepsItsOwnTags() throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let song = try decoder.decode(ImportSong.self, from: Data(ImportExamples.item("a", "needs_decision", "01 Kestrel.flac").utf8))
        #expect(importReason(song) == "No close match found")
        #expect(importSteps(song, in: .tagInPlace) == [.tryAgain, .currentTags, .remove])
        // Nothing is looked up there.
        #expect(importSteps(song, in: .registerAsIs) == [.tryAgain, .remove])
    }

    @Test func aSongOfAnImportIsDealtWith() async throws {
        let (bench, activity, actions) = try await start()
        let item = try #require(activity.imports.rows?.first)
        bench.replies["/api/library-import/batches/i1"] = ImportExamples.detail([ImportExamples.item("a", "failed", "01 Kestrel.flac")])
        await actions.loadSongs(of: item)
        let song = try #require(actions.songs[item.id]?.rows?.first)
        let path = "/api/library-import/items/a/resolve"
        bench.replies[path] = ImportExamples.detail([])
        for step in [ImportStep.tryAgain, .currentTags, .remove] { await actions.take(step, for: song, of: item) }
        #expect(sent(bench, to: path) == [["action": ["Choose": "Auto"]], ["action": ["Choose": "AsIs"]], ["action": "Dismiss"]])
        #expect(actions.failures.isEmpty)
    }

    @Test func anImportIsPausedResumedAndCancelled() async throws {
        let (bench, activity, actions) = try await start()
        let item = try #require(activity.imports.rows?.first)
        for control in [ImportControl.pause, .resume, .cancel] {
            bench.replies["/api/library-import/batches/i1/\(control.rawValue)"] = ImportExamples.batch()
            await actions.control(item, control)
            #expect(sent(bench, to: "/api/library-import/batches/i1/\(control.rawValue)").count == 1)
        }
        #expect(actions.failures.isEmpty)
    }

    // MARK: A new one

    @Test func aNewImportShowsWhatItFindsFirst() async throws {
        let (bench, activity, actions) = try await start()
        let new = actions.newImport(userID: "u1")
        bench.replies["/api/library-import/scan"] = ImportExamples.scan
        await new.scan()
        #expect(sent(bench, to: "/api/library-import/scan") == [["source_path": NSNull(), "expected_user_id": "u1"]])
        #expect(new.summary == "Found 3 unindexed albums and 2 loose tracks (40 files), 12 already indexed")
        #expect(new.mode == .registerAsIs && new.isRecommended(.registerAsIs) && !new.movesFiles && new.canStart)
        new.mode = .enrichInPlace
        #expect(new.summary == "Will enrich 7 albums and 2 loose tracks (52 files) in place, including 12 already indexed")
        new.mode = .tagAndOrganize
        #expect(new.movesFiles)
        bench.replies["/api/library-import/start"] = ImportExamples.batch(status: "queued")
        bench.replies["/api/library-import/batches"] = "[\(ImportExamples.batch(status: "queued"))]"
        #expect(await new.start())
        #expect(sent(bench, to: "/api/library-import/start") == [
            ["source_path": NSNull(), "mode": "tag_and_organize", "expected_user_id": "u1"]
        ])
        #expect(activity.imports.rows?.first?.status == .queued)
    }

    /// Files from another folder are always copied into the library.
    @Test func anotherFolderIsReadBeforeItIsImported() async throws {
        let (bench, _, actions) = try await start()
        let new = actions.newImport(userID: "u1")
        bench.replies["/api/library-import/scan"] = ImportExamples.scan
        await new.scan()
        new.usesOtherFolder = true
        #expect(!new.canStart && !new.canScan)
        new.path = " /srv/new "
        #expect(!new.canStart && new.canScan)
        bench.replies["/api/library-import/scan"] = ImportExamples.otherScan
        await new.scan()
        #expect(new.mode == .tagAndOrganize && !new.movesFiles && new.canStart && new.isFromOutside)
        bench.replies["/api/library-import/start"] = ImportExamples.batch(status: "queued")
        #expect(await new.start())
        #expect(sent(bench, to: "/api/library-import/start").first?["source_path"] as? String == "/srv/new")
        new.path = "/srv/else"
        #expect(!new.canStart)
    }

    @Test func nothingNewCannotBeStarted() async throws {
        let (bench, _, actions) = try await start()
        let new = actions.newImport(userID: "u1")
        bench.replies["/api/library-import/scan"] = ImportExamples.scan
            .replacing(#""total_units":5"#, with: #""total_units":0"#).replacing(#""total_files":40"#, with: #""total_files":0"#)
        await new.scan()
        #expect(!new.canStart && new.isRecommended(.enrichInPlace))
        new.mode = .enrichInPlace
        #expect(new.canStart)
    }

    @Test func aFolderTheServerRefusesIsExplained() async throws {
        let (bench, _, actions) = try await start()
        let new = actions.newImport(userID: "u1")
        for (code, start) in [("folder_required", "Your account has no library folder"), ("permission_not_granted", "The server does not allow"),
            ("invalid_input", "The server cannot use this folder")] {
            bench.replies.set("/api/library-import/scan", StubServer.Reply.refusal(code))
            await new.scan()
            #expect(new.problem?.hasPrefix(start) == true && new.canScan && !new.canStart, "\(code)")
        }
    }

    @Test func onlyOneImportRunsAtATime() async throws {
        let (bench, _, actions) = try await start()
        let new = actions.newImport(userID: "u1")
        bench.replies["/api/library-import/scan"] = ImportExamples.scan
        await new.scan()
        bench.replies.set("/api/library-import/start", StubServer.Reply.refusal("already_running"))
        #expect(await !new.start())
        #expect(new.problem == "Another import is still running.")
    }
}
