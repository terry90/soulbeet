import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ReplacementReviewTests {
    static let files = #"""
        {"review_id":"r1","expires_in_secs":600,"files":[
        {"file_id":"1","asset":"artwork","song_id":"s1","title":"Tide","artist":"Ann","album":"Sea","file_name":"cover.jpg"},
        {"file_id":"2","asset":"lyrics","song_id":"s2","title":"Sand","artist":"Bo","album":"Dune","file_name":"02 Sand.lrc","place":"Disc 2"}],"total":2,"offset":0,"unsupported":1}
        """#

    private let started = Started()
    private final class Started { var runs: [CareRun] = []; var asks = 0 }

    private func review(_ bench: ServerBench) -> ReplacementReview {
        ReplacementReview(
            server: CareServer(reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection)), folder: "f1",
            onStarted: { [started] in started.runs.append($0) }, onUnsure: { [started] in started.asks += 1 })
    }
    private func bodies(_ bench: ServerBench, _ path: String) -> [[String: Any]] {
        bench.server.requests.filter { $0.url.lastPathComponent == path }.map(\.json)
    }

    @Test func nothingIsTickedForReplacing() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/replace/review"] = Self.files
        let review = review(bench)
        review.covers = false
        await review.check()
        #expect(review.files.map(\.fileId) == ["1", "2"] && review.ticked.isEmpty && !review.canReplace)
        #expect(bodies(bench, "review") as NSArray == [["req": ["folder_id": "f1", "artwork": false, "lyrics": true, "offset": 0]]])
        await review.replace()
        #expect(bodies(bench, "start").isEmpty)
    }

    @Test func replacingSendsOnlyTickedFiles() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/replace/review"] = Self.files
        bench.replies["/api/library-care/replace/start"] = CareServerTests.run
        let review = review(bench)
        await review.check()
        review.ticked = ["2", "9"]
        #expect(review.canReplace && review.count == "Lyrics for 1 Song")
        await review.replace()
        #expect(bodies(bench, "start") as NSArray == [["confirmation": ["review_id": "r1", "file_ids": ["2"]]]])
        #expect(started.runs.map(\.jobId) == ["j1"] && review.hasStarted)
    }

    @Test func anExpiredReviewShowsTheNewList() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/replace/review"] = Self.files
        bench.replies.set("/api/library-care/replace/start", .refusal("delete_changed_since_preview"))
        let review = review(bench)
        await review.check()
        review.ticked = ["1"]
        await review.replace()
        #expect(review.problem == "Your files changed or this list got too old. Nothing was replaced. Look through the new list.")
        #expect(bodies(bench, "review").count == 2 && review.ticked.isEmpty && review.files.count == 2 && !review.hasStarted)
    }

    @Test func aLostAnswerIsNotRepeated() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/replace/review"] = Self.files
        bench.replies.set("/api/library-care/replace/start", .init(status: 504, body: ""))
        let review = review(bench)
        await review.check()
        review.ticked = ["1"]
        await review.replace()
        #expect(bodies(bench, "start").count == 1 && started.asks == 1 && review.files.isEmpty && review.problem != nil)
    }

    /// The server names only so many files at once.
    @Test func aLongListComesInParts() async throws {
        let bench = try await ServerBench()
        let long = Self.files.replacing(#""total":2"#, with: #""total":5"#)
        bench.replies["/api/library-care/replace/review"] = long
        let review = review(bench)
        await review.check()
        #expect(review.range == 1...2 && review.next == 2 && review.previous == nil)
        review.ticked = ["1"]
        bench.replies["/api/library-care/replace/review"] = long.replacing(#""offset":0"#, with: #""offset":2"#)
        await review.show(from: 2)
        #expect(review.range == 3...4 && review.next == 4 && review.previous == 0 && review.ticked.isEmpty)
        // After a refusal, the same part is read again.
        bench.replies.set("/api/library-care/replace/start", .refusal("delete_changed_since_preview"))
        review.ticked = ["1"]
        await review.replace()
        #expect(bodies(bench, "review").compactMap { ($0["req"] as? [String: Any])?["offset"] as? Int } == [0, 2, 2])
    }

    @Test func nothingChosenAsksNothing() async throws {
        let bench = try await ServerBench()
        let review = review(bench)
        (review.covers, review.lyrics) = (false, false)
        await review.check()
        #expect(bench.server.requests.isEmpty)
    }

    @Test func namesWhatIsReplaced() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/library-care/replace/review"] = Self.files
        let review = review(bench)
        await review.check()
        review.ticked = ["1"]
        #expect(review.count == "1 Cover")
        review.ticked = ["1", "2"]
        #expect(review.count == "2 Files")
    }
}
