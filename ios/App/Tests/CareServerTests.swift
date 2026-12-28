import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct CareServerTests {
    static let audit = #"""
        {"audited_at":"2026-12-26","sample_limit":50,"folders_audited":[{"folder_id":"f1","name":"Music","exists":true}],
        "summary":{"total_songs_in_navidrome":9,"total_audio_files_on_disk":9,"untracked_on_disk":1,"missing_in_navidrome":1,"split_albums":1,"missing_mbids":2,"missing_cover_art":3,"missing_lyrics":4},
        "truncated":true,"untracked_on_disk":[{"filename":"a.flac","relative_path":"x/a.flac","folder_id":"f1","folder_name":"Music"}],
        "missing_in_navidrome":[{"song_id":"s9","title":"Gone","artist":"Ann","album":"Sea"}],
        "split_albums":[{"album":"Sea","artist":"Ann","folders":["/a","/b"],"folder_names":["Music","More"],"track_count":4}],
        "missing_mbids":[{"song_id":"s1","title":"Tide","artist":"Ann","album":"Sea","folder_id":"f1"}],"missing_cover_art":[],"missing_lyrics":[]}
        """#
    static let run = #"""
        {"job_id":"j1","state":"running","total":10,"processed":4,"artwork_written":1,"lyrics_written":2,"skipped":0,"not_found":1,"errors":0,
        "recent_entries":[],"artwork":true,"lyrics":true,"replacing":false,"stopping":false,"artwork_not_found":1,"lyrics_not_found":0,"waiting":0,"kept_changed":0,"kept_better":0,
        "missed":[{"song_id":"s1","title":"Tide","artist":"Ann","album":"Sea","artwork_status":"not_found"}]}
        """#
    static let duplicates = #"""
        {"total_groups":1,"total_extra_copies":1,"groups":[{"group_key":"ann|tide","artist":"Ann","title":"Tide","same_recording":true,"recommended_keep_song_id":"s1","copies":[
        {"song_id":"s1","title":"Tide","artist":"Ann","album":"Sea","format":"flac","bitrate_kbps":900,"file_size_bytes":30000000,"starred":true,"rating":5,"play_count":12,"is_lossless":true,"is_own_folder":true,"folder_label":"Music"},
        {"song_id":"s2","title":"Tide","artist":"Ann","album":"Best Of","format":"mp3","bitrate_kbps":128,"starred":false,"rating":0,"play_count":0,"is_lossless":false,"is_own_folder":true}]}]}
        """#
    static let low = #"""
        {"total":1,"offset":0,"limit":50,"items":[{"song_id":"s2","title":"Tide","artist":"Ann","album":"Sea","format":"mp3","bitrate_kbps":128,"duration_secs":200,"folder_id":"f1","folder_name":"Music","recording_mbid":"m1","has_musicbrainz_match":true,"is_own_folder":true,"archival_eligible":true}]}
        """#

    private func care(_ bench: ServerBench) -> CareServer {
        CareServer(reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection))
    }

    @Test func readsWhatWasFound() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/audit"] = Self.audit
        let found = try await care(bench).audit(folder: "f1")
        #expect(found.summary.fileIssues == 3 && found.summary.missingMbids == 2 && found.missingMbids.map(\.title) == ["Tide"])
        #expect(found.splitAlbums.first?.folderNames == ["Music", "More"] && found.untrackedOnDisk.first?.relativePath == "x/a.flac")
        #expect(bench.server.requests.first?.json as? NSDictionary == ["folder_id": "f1", "sample_limit": 50])
    }

    @Test func readsCopiesAndLowQuality() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/duplicates"] = Self.duplicates
        bench.replies["/api/library-care/low-bitrate"] = Self.low
        let care = care(bench)
        let groups = try await care.duplicates(folder: "f 1").groups
        #expect(groups.first?.copies.map(\.id) == ["s1", "s2"] && bench.server.requests.last?.url.query() == "folder_id=f%201")
        let low = try await care.lowQuality(folder: nil, filter: .under192, from: 50, most: 50)
        #expect(low.items.first?.archivalEligible == true)
        #expect(bench.server.requests.last?.json as? NSDictionary == ["query": ["max_bitrate_kbps": 192, "offset": 50, "limit": 50]])
    }

    @Test func findAndAddSendsTheSelection() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/backfill/start"] = Self.run
        let run = try await care(bench).findAndAdd(covers: true, lyrics: false, folder: nil)
        #expect(run.processed == 4 && run.missed?.first?.artworkStatus == "not_found" && !run.isOver)
        #expect(
            bench.server.requests.last?.json as? NSDictionary == [
                "req": ["selection": ["kind": "all_missing_from_audit", "limit": 100], "artwork": true, "lyrics": false, "overwrite": false]
            ])
    }

    @Test func noRunIsNothing() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/backfill/status"] = "null"
        bench.replies["/api/library-care/backfill/cancel"] = "null"
        #expect(try await care(bench).run() == nil)
        #expect(try await care(bench).stop() == nil)
    }

    /// An older server says less about a run.
    @Test func readsAnOldRun() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/backfill/status"] =
            #"{"job_id":"j","state":"completed","total":3,"processed":3,"artwork_written":1,"lyrics_written":0,"skipped":0,"not_found":0,"errors":0}"#
        #expect(try await care(bench).run()?.isOver == true)
    }

    @Test func anUpgradeNamesTheSong() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/archival-upgrades/trigger"] = #"{"outcome":"already_scheduled","upgrade_id":"u1"}"#
        #expect(try await care(bench).upgrade(UpgradeListTests.song("s2")) == "already_scheduled")
        #expect(
            bench.server.requests.last?.json as? NSDictionary == [
                "req": [
                    "navidrome_song_id": "s2", "artist": "Ann", "title": "Ts2", "album": "Sea", "recording_mbid": "m1", "folder_id": "f1",
                    "codec": "mp3", "duration_s": 200, "trigger_reason": "manual",
                ]
            ])
    }
}
