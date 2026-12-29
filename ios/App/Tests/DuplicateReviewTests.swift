import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct DuplicateReviewTests {
    static let reviewed = #"""
        {"entries":[
        {"song_id":"s2","title":"Tide","artist":"Ann","album":"Best Of","format":"mp3","bitrate_kbps":128,"file_size_bytes":4000000,"guard":{"song_id":"s2","is_pending_discovery":false,"can_delete":true,"sole_owner":true,"other_listeners":[],"own_playlists":["Late Drive"]}},
        {"song_id":"s3","title":"Tide","artist":"Ann","album":"Live","file_size_bytes":5000000,"guard":{"song_id":"s3","is_pending_discovery":false,"can_delete":false,"sole_owner":false,"other_listeners":[{"kind":"other_listener_mark","summary":"secret"}]}}],
        "confirmation":{"review_id":"r1","song_ids":["s2"]},"deletable_count":1,"protected_count":1,"blocked_count":0,"reclaimable_bytes":4000000}
        """#
    static let deleted = #"{"deleted_count":1,"protected_count":1,"blocked_count":0,"reclaimed_bytes":4000000,"entries":[],"message":""}"#

    static func copy(_ id: String, _ format: String? = "mp3", _ rate: Int? = 128, own: Bool = true) -> DuplicateCopy {
        DuplicateCopy(
            songId: id, title: "Tide", artist: "Ann", album: "Sea", format: format, bitrateKbps: rate, fileSizeBytes: 1, starred: false, rating: 0,
            playCount: 0, isLossless: format == "flac", isOwnFolder: own, folderLabel: nil)
    }
    static func group(_ copies: [DuplicateCopy], same: Bool? = true, keep: String? = "a", key: String = "g") -> DuplicateGroup {
        DuplicateGroup(groupKey: key, artist: "Ann", title: "Tide", sameRecording: same, recommendedKeepSongId: keep, copies: copies)
    }

    private func review(_ bench: ServerBench, _ groups: [DuplicateGroup], removed: @escaping () -> Void = {}) -> DuplicateReview {
        DuplicateReview(
            groups: groups, server: CareServer(reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection)),
            onRemoved: removed)
    }
    private func paths(_ bench: ServerBench) -> [String] { bench.server.requests.map { $0.url.lastPathComponent } }

    @Test func nothingIsChosenAtFirst() async throws {
        #expect(review(try await ServerBench(), [Self.group([Self.copy("a", "flac"), Self.copy("b")])]).chosen.isEmpty)
    }

    @Test func onlyClearlyWorseCopiesAreSelected() {
        func worse(_ copies: [DuplicateCopy], same: Bool? = true, keep: String? = "a") -> [String] {
            lowerQualityCopies(Self.group(copies, same: same, keep: keep))
        }
        let best = Self.copy("a", "flac", 900)
        #expect(worse([best, Self.copy("b"), Self.copy("c", "FLAC", 700)]) == ["b"])
        #expect(worse([Self.copy("a", "mp3", 320), Self.copy("b", "MP3", 128), Self.copy("c", "mp3", nil), Self.copy("d", "aac", 96)]) == ["b"])
        // Another recording, one that nobody knows, and somebody else's folder.
        #expect(worse([best, Self.copy("b")], same: false).isEmpty && worse([best, Self.copy("b")], same: nil).isEmpty)
        #expect(worse([best, Self.copy("b", own: false)]).isEmpty && worse([best, Self.copy("b")], keep: nil).isEmpty)
        #expect(worse([Self.copy("a", "flac", 900, own: false), Self.copy("b")]).isEmpty)
    }

    @Test func anAutomaticChoiceNamesTheBetterCopy() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/duplicates/preview-delete"] = Self.reviewed
        let review = review(bench, [Self.group([Self.copy("a", "flac"), Self.copy("b"), Self.copy("c", "flac")])])
        review.chooseLowerQuality()
        review.toggle("c")
        await review.check()
        let sent = try #require(bench.server.requests.last?.json["selections"] as? [[String: Any]])
        #expect(sent.count == 2)
        #expect(sent.contains { $0["song_id"] as? String == "b" && $0["keep_song_id"] as? String == "a" })
        #expect(sent.contains { $0["song_id"] as? String == "c" && $0["keep_song_id"] is NSNull })
    }

    /// Choosing the better copy itself takes back what relied on it.
    @Test func choosingTheBetterCopyCancelsTheOthers() async throws {
        let review = review(try await ServerBench(), [Self.group([Self.copy("a", "flac"), Self.copy("b"), Self.copy("c", "flac")])])
        review.chooseLowerQuality()
        #expect(Set(review.chosen.keys) == ["b"])
        review.toggle("a")
        #expect(Set(review.chosen.keys) == ["a"])
    }

    @Test func atMost50Copies() async throws {
        let groups = (0..<60).map { Self.group([Self.copy("a\($0)", "flac"), Self.copy("b\($0)"), Self.copy("c\($0)", "flac")], keep: "a\($0)", key: "g\($0)") }
        let review = review(try await ServerBench(), groups)
        review.chooseLowerQuality()
        #expect(review.chosen.count == 50)
        review.toggle("c1")
        #expect(review.chosen.count == 50 && review.chosen["c1"] == nil && !review.canChoose("c1"))
    }

    @Test func notEveryCopyOfASong() async throws {
        let review = review(try await ServerBench(), [Self.group([Self.copy("a", "flac"), Self.copy("b")]), Self.group([Self.copy("x"), Self.copy("y", own: false)], key: "h")])
        review.toggle("b")
        #expect(!review.canChoose("a"))
        review.toggle("a")
        #expect(Set(review.chosen.keys) == ["b"])
        // The other copy belongs to somebody else, and stays.
        #expect(review.canChoose("x") && !review.canChoose("y"))
    }

    @Test func deletesExactlyWhatWasReviewed() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/duplicates/preview-delete"] = Self.reviewed
        bench.replies["/api/library-care/duplicates/execute-delete"] = Self.deleted
        var removed = 0
        let review = review(bench, [Self.group([Self.copy("a", "flac"), Self.copy("s2"), Self.copy("s3", "flac")])]) { removed += 1 }
        review.toggle("s2")
        await review.check()
        let preview = try #require(review.preview)
        #expect(paths(bench) == ["preview-delete"] && preview.entries.map(\.isGoing) == [true, false] && preview.confirmation != nil)
        #expect(preview.entries[1].reason == "Another listener has marked it" && preview.entries[0].reason == nil)
        await review.remove()
        #expect(bench.server.requests.last?.json as? NSDictionary == ["confirmation": ["review_id": "r1", "song_ids": ["s2"]]])
        #expect(review.result == "1 copy was removed. 1 copy was kept." && review.preview == nil && review.chosen.isEmpty && removed == 1)
        await review.remove()
        #expect(paths(bench) == ["preview-delete", "execute-delete"])
    }

    @Test(arguments: [
        #""confirmation":{"review_id":"r1","song_ids":["s2"]}"#: #""confirmation":null"#,
        #""song_ids":["s2"]}"#: #""song_ids":["s2","s3"]}"#,
        #""deletable_count":1"#: #""deletable_count":2"#,
    ])
    func anUnclearReviewRemovesNothing(old: String, new: String) async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/duplicates/preview-delete"] = Self.reviewed.replacing(old, with: new)
        let review = review(bench, [Self.group([Self.copy("a", "flac"), Self.copy("s2")])])
        review.toggle("s2")
        await review.check()
        #expect(review.preview?.confirmable == nil)
        await review.remove()
        #expect(paths(bench) == ["preview-delete"])
    }

    @Test func aChangedChoiceNeedsANewReview() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/duplicates/preview-delete"] = Self.reviewed
        let review = review(bench, [Self.group([Self.copy("a", "flac"), Self.copy("s2"), Self.copy("s3")])])
        review.toggle("s2")
        await review.check()
        review.toggle("s3")
        #expect(review.preview == nil)
        await review.remove()
        #expect(paths(bench) == ["preview-delete"])
    }

    @Test func aLostAnswerIsNotRepeated() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/duplicates/preview-delete"] = Self.reviewed
        bench.replies.set("/api/library-care/duplicates/execute-delete", .init(status: 504, body: ""))
        var removed = 0
        let review = review(bench, [Self.group([Self.copy("a", "flac"), Self.copy("s2")])]) { removed += 1 }
        review.toggle("s2")
        await review.check()
        await review.remove()
        #expect(review.problem == "Could not tell whether the copies were removed. Look at the new list." && review.preview == nil && removed == 1)
        #expect(paths(bench) == ["preview-delete", "execute-delete"])
    }

    @Test func aRefusalRemovesNothing() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/duplicates/preview-delete"] = Self.reviewed
        bench.replies.set("/api/library-care/duplicates/execute-delete", .refusal("delete_changed_since_preview"))
        let review = review(bench, [Self.group([Self.copy("a", "flac"), Self.copy("s2")])])
        review.toggle("s2")
        await review.check()
        await review.remove()
        #expect(review.problem == "Something changed after your review, so nothing was removed. Review the copies again." && review.preview == nil)
    }
}
