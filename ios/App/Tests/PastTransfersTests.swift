import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// The server lists a download only until it is over, so the app has to remember the rest.
@MainActor
final class PastTransfersTests {
    private let folder = URL.temporaryDirectory.appending(path: "PastTransfers-\(UUID().uuidString)", directoryHint: .isDirectory)
    private let core = FakeCore()
    private var ends: [String: TransferEnd] = [:]
    private var asked: [String] = []

    init() throws { try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true) }
    deinit { try? FileManager.default.removeItem(at: folder) }

    /// The app, opened once more.
    private func start() -> TransferStore {
        TransferStore(memory: TransferMemory(file: folder.appending(path: "transfers.json")), end: { [weak self] job in
            self?.asked.append(job)
            guard let end = self?.ends[job] else { throw URLError(.notConnectedToInternet) }
            return end
        }) { [core] in core }
    }

    private func group(
        _ id: String, _ section: FfiTransferSection = .inProgress, job: String? = nil, notes: [FfiTransferNote] = [],
        ending: FfiTransferState? = nil, songs: Int = 1
    ) -> FfiTransferGroup {
        var group = FfiTransferGroup.fake(
            id, section, isAlbum: songs > 1, notes: notes, ending: ending, items: (0..<songs).map { .fake("\(id)-\($0)") }, removable: [id])
        group.details.jobId = job
        return group
    }

    private func list(_ groups: [FfiTransferGroup] = [], number: UInt32 = 1) -> FfiTransferSnapshot {
        var list = FfiTransferSnapshot.fake(groups)
        list.lists = number
        return list
    }

    private func until(_ isDone: () -> Bool) async throws {
        for _ in 0..<200 where !isDone() { try await Task.sleep(for: .milliseconds(5)) }
    }

    @Test func whatIsOverStaysAfterARestart() async throws {
        let first = start()
        first.received(list([
            group("a", .completed, ending: .inLibrary, songs: 3), group("b", .failed, notes: [.problem(problem: .badFile)]),
        ]))
        let next = start()
        core.answers.transfers = list()
        await next.refresh()
        let done = try #require(next.groups(in: .completed).first)
        #expect(done.title == "Morning Tide" && next.text(of: done) == "In library" && next.songs(of: done) == 3)
        let failed = try #require(next.groups(in: .failed).first)
        #expect(next.text(of: failed) == "The file did not pass the quality check")
        #expect(next.hasGroups && next.hasHistory && next.badge == 0)
    }

    /// Before the server answers, and without a connection.
    @Test func isThereAtOnce() async {
        start().received(list([group("a", .completed, ending: .inLibrary)]))
        let next = start()
        core.answers.transfers = .fake(freshness: .asking)
        await next.refresh()
        #expect(next.groups(in: .completed).map(\.groupId) == ["a"])
    }

    @Test func learnsWhatEndedWhileTheAppWasClosed() async throws {
        start().received(list([group("a", job: "j1"), group("b", job: "j2"), group("c", job: "j3"), group("d", job: "j4")]))
        ends = ["j1": .completed("In library"), "j2": .failed("No source has this song"), "j3": .gone, "j4": .running]
        let next = start()
        next.received(list())
        try await until { self.asked.count == 4 && !next.groups(in: .failed).isEmpty }
        #expect(next.groups(in: .completed).map(\.groupId) == ["a"] && next.groups(in: .failed).map(\.groupId) == ["b"])
        #expect(next.groups(in: .inProgress).isEmpty)
        // Neither what is over nor what is gone is asked for again.
        asked = []
        let last = start()
        last.received(list())
        try await until { !self.asked.isEmpty }
        #expect(asked == ["j4"])
        #expect(last.groups(in: .completed).count == 1)
    }

    /// An album can be several jobs, and it is over when all of them are.
    @Test func anAlbumIsOverWithItsLastSong() async throws {
        var album = group("a", songs: 3)
        for (index, job) in ["j1", "j2", "j3"].enumerated() { album.items[index].details?.jobId = job }
        start().received(list([album]))
        ends = ["j1": .completed("In library"), "j2": .running, "j3": .failed("x")]
        let next = start()
        next.received(list())
        try await until { self.asked.count == 3 }
        try await Task.sleep(for: .milliseconds(20))
        #expect(!next.hasGroups)
        ends["j2"] = .completed("In library")
        next.received(list(number: 2))
        try await until { next.hasGroups }
        let failed = try #require(next.groups(in: .failed).first)
        #expect(next.text(of: failed) == "1 failed" && next.songs(of: failed) == 3)
    }

    @Test func asksOncePerListAndOnlyALiveOne() async throws {
        start().received(list([group("a", job: "j1")]))
        let next = start()
        var stale = list()
        stale.freshness = .stale
        next.received(stale)
        next.received(list(number: 2))
        next.received(list(number: 2))
        try await until { !self.asked.isEmpty }
        #expect(asked == ["j1"])
        next.received(list(number: 3))
        try await until { self.asked.count > 1 }
        #expect(asked == ["j1", "j1"])
    }

    @Test func whatTheServerListsIsNotAskedForNorShownTwice() async throws {
        let first = start()
        first.received(list([group("batch", job: "j1")]))
        first.received(list([group("item", .completed, job: "j1", ending: .inLibrary)]))
        let next = start()
        next.received(list([group("other", .completed, job: "j1", ending: .inLibrary)]))
        #expect(next.groups(in: .completed).map(\.groupId) == ["other"])
        try await Task.sleep(for: .milliseconds(30))
        #expect(asked.isEmpty)
    }

    /// It has a row of its own as long as it waits for its listener.
    @Test func aSongThatWaitsForASourceIsNotOver() async throws {
        start().received(list([group("a", job: "j1")]))
        let next = start()
        next.received(list([.waiting("j1", title: "Lanterns")]))
        try await Task.sleep(for: .milliseconds(30))
        #expect(asked.isEmpty && next.groups(in: .completed).isEmpty)
    }

    @Test func removingAndClearingLast() async {
        start().received(list([
            group("a", .completed, ending: .inLibrary), group("b", .completed, ending: .inLibrary), group("c", .failed),
        ]))
        core.answers.transfers = list()
        let next = start()
        await next.refresh()
        await next.remove(next.groups(in: .completed)[0])
        #expect(next.groups(in: .completed).count == 1 && core.journal.all.isEmpty)
        await next.clearHistory()
        #expect(next.groups(in: .completed).isEmpty && !next.hasHistory)
        let last = start()
        await last.refresh()
        #expect(last.groups(in: .completed).isEmpty && last.groups(in: .failed).map(\.groupId) == ["c"])
    }

    /// Removed in the core's list, too.
    @Test func whatWasRemovedDoesNotComeBack() async {
        let store = start()
        let failed = group("c", .failed)
        core.answers.transfers = list([failed])
        await store.refresh()
        core.answers.transfers = list()
        await store.remove(failed)
        let next = start()
        await next.refresh()
        #expect(next.groups(in: .failed).isEmpty && !next.hasGroups)
    }

    @Test func remembersTheLastHundred() async {
        start().received(list((0..<130).map { group("g\($0)", .completed, ending: .inLibrary) }))
        core.answers.transfers = list()
        let next = start()
        await next.refresh()
        #expect(next.groups(in: .completed).count == 100)
    }

    @Test func aDamagedFileCountsAsEmpty() async throws {
        try Data("[{".utf8).write(to: folder.appending(path: "transfers.json"))
        let store = start()
        core.answers.transfers = list()
        await store.refresh()
        #expect(!store.hasGroups)
        store.received(list([group("a", .completed, ending: .inLibrary)]))
        let next = start()
        await next.refresh()
        #expect(next.hasGroups)
    }

    // MARK: The server's record

    @Test(arguments: [
        ("done", "", TransferEnd.completed("In library")), ("cancelled", "", .completed("Cancelled")), ("dismissed", "", .gone),
        ("downloading", "", .running), ("needs_decision", "", .running), ("something_new", "", .running),
        ("failed", "", .failed("The download did not finish")),
        ("failed", #","failure":{"stage":"source_search","code":"search_no_results","retry":"not_retryable","message":"/music/secret"}"#, .failed("No source has this song")),
        ("failed", #","failure":{"stage":"transfer","code":"peer_offline","retry":"not_retryable","message":"x"}"#, .failed("The source went offline")),
        ("failed", #","failure":{"stage":"later","code":"later","retry":"later","message":"/music/secret"}"#, .failed("The download did not finish")),
    ])
    func readsHowADownloadEnded(state: String, failure: String, end: TransferEnd) async throws {
        let bench = try await ServerBench()
        bench.replies["/api/downloads/diagnostics"] = #"{"job_id":"j1","state":"\#(state)"\#(failure),"attempts":[],"timeline":[]}"#
        #expect(try await records(bench).end(of: "j1") == end)
        #expect(bench.server.requests.first?.json as? NSDictionary == ["job_id": "j1"])
    }

    @Test func aDownloadTheServerForgotIsGone() async throws {
        let bench = try await ServerBench()
        bench.replies.all.withLock {
            $0["/api/downloads/diagnostics"] = .init(
                status: 404, body: #"{"message":"Job not found","code":404,"data":{"ServerError":{"message":"Job not found","code":404}}}"#)
        }
        #expect(try await records(bench).end(of: "j1") == .gone)
        bench.replies.all.withLock { $0["/api/downloads/diagnostics"] = .init(status: 500, body: "{}") }
        await #expect(throws: (any Error).self) { try await self.records(bench).end(of: "j1") }
    }

    @Test func aRequestCanGoOnAsAnotherJob() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/downloads/diagnostics"] = #"{"job_id":"j1","state":"failed","continued_by":"j2"}"#
        _ = try await records(bench).end(of: "j1")
        #expect(bench.server.requests.map { $0.json["job_id"] as? String } == ["j1", "j2"])
    }

    private func records(_ bench: ServerBench) -> TransferRecords {
        TransferRecords(writer: ServerWriter(session: bench.session, connection: bench.connection))
    }
}
