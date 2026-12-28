import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// Answers what a test gives it, and remembers what it was asked.
@MainActor
final class FakeCare: CareAsking {
    var audits: [String?: Result<CareAudit, any Error>] = [:]
    var groups: Result<DuplicatesReport, any Error> = .success(DuplicatesReport(totalGroups: 0, groups: []))
    var low: Result<LowQualityReport, any Error> = .success(LowQualityReport(total: 0, items: []))
    /// One answer after the other; the last one stays.
    var runs: [CareRun?] = [nil]
    var started: Result<CareRun, any Error> = .failure(SignInError.notOffered)
    var upgraded: Result<String, any Error> = .success("enqueued")
    private(set) var asked: [String] = []
    /// Waits before the answer of a look through the library.
    var gate: (() async -> Void)?

    func audit(folder: String?) async throws -> CareAudit {
        asked.append("audit \(folder ?? "-")")
        let answer = audits[folder] ?? .success(.fake())
        await gate?()
        return try answer.get()
    }
    func duplicates(folder: String?) async throws -> DuplicatesReport {
        asked.append("duplicates \(folder ?? "-")")
        return try groups.get()
    }
    func lowQuality(folder: String?, filter: QualityFilter, from offset: Int, most: Int) async throws -> LowQualityReport {
        asked.append("low \(folder ?? "-") \(filter.rawValue) \(offset) \(most)")
        return try low.get()
    }
    func findAndAdd(covers: Bool, lyrics: Bool, folder: String?) async throws -> CareRun {
        asked.append("find \(covers) \(lyrics) \(folder ?? "-")")
        return try started.get()
    }
    func run() async throws -> CareRun? {
        asked.append("run")
        return runs.count > 1 ? runs.removeFirst() : runs[0]
    }
    func stop() async throws -> CareRun? {
        asked.append("stop")
        return .fake(processed: 2, stopping: true)
    }
    func upgrade(_ song: LowQualitySong) async throws -> String {
        asked.append("upgrade \(song.songId)")
        return try upgraded.get()
    }
    func count(_ what: String) -> Int { asked.count { $0.hasPrefix(what) } }
}

extension CareAudit {
    static func fake(covers: Int = 0, lyrics: Int = 0, unmatched: [CareSong] = [], folders: [Folder] = []) -> CareAudit {
        CareAudit(
            foldersAudited: folders, summary: Summary(missingMbids: unmatched.count, missingCoverArt: covers, missingLyrics: lyrics),
            untrackedOnDisk: [], missingInNavidrome: [], splitAlbums: [], missingMbids: unmatched)
    }
}

extension CareRun {
    static func fake(
        id: String = "j1", _ state: String = "running", processed: Int = 0, covers: Int = 0, lyrics: Int = 0, errors: Int = 0,
        replacing: Bool = false, stopping: Bool = false, notFound: (covers: Int, lyrics: Int) = (0, 0), waiting: Int = 0,
        keptChanged: Int = 0, keptBetter: Int = 0, missed: [Miss] = []
    ) -> CareRun {
        CareRun(
            jobId: id, state: state, total: 10, processed: processed, artworkWritten: covers, lyricsWritten: lyrics, errors: errors,
            artwork: true, lyrics: true, replacing: replacing, stopping: stopping, artworkNotFound: notFound.covers,
            lyricsNotFound: notFound.lyrics, waiting: waiting, keptChanged: keptChanged, keptBetter: keptBetter, missed: missed)
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct CareStoreTests {
    let server = FakeCare()
    let store: CareStore

    init() {
        let server = server
        store = CareStore(server: server, pause: .milliseconds(5))
    }

    private func until(_ isTrue: () -> Bool) async throws {
        while !isTrue() { try await Task.sleep(for: .milliseconds(2)) }
    }

    // MARK: Looking

    @Test func threeScansAreIndependent() async {
        server.audits[nil] = .success(.fake(covers: 3))
        server.groups = .failure(URLError(.timedOut))
        server.low = .success(LowQualityReport(total: 7, items: []))
        await store.scan()
        #expect(store.audit.known?.summary.missingCoverArt == 3 && store.lowQuality.known?.total == 7)
        #expect(store.duplicates.known == nil && store.duplicates.failure != nil && !store.isScanning)
    }

    @Test func nothingFoundIsNotTheSameAsNotChecked() async {
        #expect(store.audit.known == nil && store.audit.failure == nil)
        server.groups = .failure(SignInError.server(500))
        await store.scan()
        #expect(store.duplicates.known == nil && store.lowQuality.known?.total == 0)
    }

    /// What was known stays while it is checked again, and when that fails.
    @Test func aFailedCheckKeepsTheCounts() async {
        server.audits[nil] = .success(.fake(lyrics: 4))
        await store.scan()
        server.audits[nil] = .failure(URLError(.timedOut))
        await store.scan()
        #expect(store.audit.known?.summary.missingLyrics == 4 && store.audit.failure != nil)
    }

    @Test func anotherFolderDropsOldAnswers() async throws {
        server.audits[nil] = .success(.fake(covers: 9, folders: [.init(folderId: "f1", name: "One"), .init(folderId: "f2", name: "Two")]))
        server.audits["f1"] = .success(.fake(covers: 1, folders: [.init(folderId: "f1", name: "One")]))
        var isHeld = true
        server.gate = { while isHeld { await Task.yield() } }
        async let old: Void = store.scan()
        try await until { server.count("audit") == 1 }
        server.gate = nil
        await store.choose(folder: "f1")
        isHeld = false
        await old
        #expect(store.audit.known?.summary.missingCoverArt == 1 && server.asked.contains("duplicates f1") && !store.isScanning)
        await store.choose(folder: nil)
        await store.choose(folder: "f1")
        // The one folder does not take the others out of the choice.
        #expect(store.folders.map(\.name) == ["One", "Two"])
    }

    @Test func signingOutDropsAnAnswer() async throws {
        server.audits[nil] = .success(.fake(covers: 9))
        var isHeld = true
        server.gate = { while isHeld { await Task.yield() } }
        async let scan: Void = store.scan()
        try await until { server.count("audit") == 1 }
        store.close()
        isHeld = false
        await scan
        #expect(store.audit.known == nil && !store.isScanning)
    }

    @Test func anOldServerSaysSo() async {
        server.audits[nil] = .failure(SignInError.notOffered)
        await store.scan()
        #expect(store.audit.failure == "Update Soulbeet on your server to use Care here.")
        #expect(careText(FfiError.Offline(detail: "")) == "Care needs a connection to your Soulbeet server.")
    }

    // MARK: Finding and adding

    @Test func onlyWhatIsMissingIsLookedFor() async {
        server.audits[nil] = .success(.fake(covers: 2))
        server.started = .success(.fake())
        await store.scan()
        #expect(store.wantsCovers && !store.wantsLyrics)
        await store.start()
        #expect(server.asked.last == "find true false -" && store.run?.jobId == "j1")
        await store.start()
        #expect(server.count("find") == 1)
    }

    @Test func nothingChosenStartsNothing() async {
        server.audits[nil] = .success(.fake(covers: 2, lyrics: 2))
        await store.scan()
        store.choosesCovers = false
        store.choosesLyrics = false
        await store.start()
        #expect(server.count("find") == 0)
    }

    @Test func followsTheRunUntilItEnds() async throws {
        server.runs = [.fake(processed: 1), .fake(processed: 5), .fake("completed", processed: 10, covers: 2), nil]
        let page = Task { await store.follow() }
        try await until { store.run?.state == "completed" }
        // What it added changes the counts.
        try await until { server.count("audit") == 2 }
        #expect(store.shownRun?.artworkWritten == 2)
        let asked = server.count("run")
        try await Task.sleep(for: .milliseconds(60))
        #expect(server.count("run") == asked)
        page.cancel()
        await page.value
    }

    @Test func aRunCanEndWhileThePageIsClosed() async throws {
        server.runs = [.fake(processed: 1)]
        await store.scan()
        await store.askForRun()
        server.runs = [.fake("completed", processed: 10, lyrics: 1)]
        let page = Task { await store.follow() }
        try await until { server.count("audit") == 2 }
        #expect(store.shownRun?.lyricsWritten == 1)
        page.cancel()
    }

    @Test func anOldResultIsNotShown() async throws {
        server.runs = [.fake("completed", covers: 3)]
        let page = Task { await store.follow() }
        try await until { store.audit.known != nil }
        #expect(store.shownRun == nil)
        page.cancel()
    }

    @Test func aRunFromTheWebsiteIsShown() async throws {
        server.runs = [.fake(processed: 4)]
        let page = Task { await store.follow() }
        try await until { store.shownRun?.processed == 4 }
        page.cancel()
    }

    /// The server was started again, which ends a run without a word.
    @Test func aLostRunHasFailed() async throws {
        server.runs = [.fake(processed: 4), nil]
        let page = Task { await store.follow() }
        try await until { store.run?.state == "failed" }
        page.cancel()
    }

    @Test func stopIsSentOnce() async throws {
        server.runs = [.fake(processed: 1)]
        await store.askForRun()
        async let first: Void = store.stop()
        async let second: Void = store.stop()
        _ = await (first, second)
        await store.stop()
        #expect(server.count("stop") == 1 && store.run?.stopping == true)
    }

    /// It may have started after all, or another device was first.
    @Test func aRefusedStartAsksForTheRun() async throws {
        server.audits[nil] = .success(.fake(covers: 2))
        await store.scan()
        server.started = .failure(ServerRefusal(status: 409, body: Data(StubServer.Reply.refusal("already_running").body.utf8)))
        server.runs = [.fake(processed: 1)]
        await store.start()
        #expect(store.refused == "Covers and lyrics are already being updated." && store.run?.processed == 1)
    }

    /// Two answers can come in the wrong order.
    @Test func anOlderReportIsIgnored() async {
        server.runs = [.fake(processed: 5), .fake(processed: 3)]
        await store.askForRun()
        await store.askForRun()
        #expect(store.run?.processed == 5)
    }

    // MARK: Words

    private func box(_ gaps: (Int, Int)?, run: CareRun? = nil, covers: Bool = true, lyrics: Bool = true, failure: String? = nil) -> CareBox {
        CareBox(
            gaps: gaps.map { CareGaps(covers: $0.0, lyrics: $0.1) }, wants: (covers && gaps?.0 != 0, lyrics && gaps?.1 != 0), run: run, failure: failure)
    }

    @Test func saysWhatCanBeDone() {
        #expect(box((2, 3)).title == "Missing Artwork & Lyrics" && box((2, 3)).act == .find("Find & Add"))
        #expect(box((2, 0)).act == .find("Find & Add Covers") && box((2, 3), covers: false).act == .find("Find & Add Lyrics"))
        #expect(box((2, 3)).note == "Soulbeet looks online and adds only what’s missing.")
        #expect(box((60, 60)).note == "Soulbeet checks up to 100 songs at a time and adds only what’s missing.")
        #expect(box((0, 0)).title == "Covers & Lyrics Are Complete" && box((0, 0)).act == nil && box((0, 0)).isGood)
        #expect(box(nil, failure: "No.").note == "No." && box(nil, failure: "No.").act == .scan && box(nil, failure: "No.").isWarning)
    }

    @Test func saysHowFarARunIs() {
        let box = box((2, 3), run: .fake(processed: 3))
        #expect(box.title == "Adding Covers & Lyrics" && box.note == "3 of 10 songs checked" && box.progress == 0.3 && box.act == .stop)
        #expect(self.box((2, 3), run: .fake("scanning")).act == nil && self.box((2, 3), run: .fake("scanning")).note == "Updating your library…")
        #expect(self.box((2, 3), run: .fake(stopping: true)).act == nil)
        #expect(self.box((2, 3), run: .fake(processed: 3, replacing: true)).note == "3 of 10 files checked")
    }

    @Test func saysWhatARunDid() {
        func done(_ run: CareRun, _ gaps: (Int, Int) = (1, 1)) -> CareBox { box(gaps, run: run) }
        #expect(done(.fake("completed", covers: 1)).title == "Added 1 Cover")
        #expect(done(.fake("completed", lyrics: 2)).title == "Added Lyrics for 2 Songs")
        #expect(done(.fake("completed", covers: 2, lyrics: 1)).title == "Added 2 Covers and Lyrics for 1 Song")
        #expect(done(.fake("completed")).title == "No New Covers or Lyrics")
        #expect(done(.fake("completed", covers: 2, replacing: true)).title == "Replaced 2 Covers")
        let missed = done(.fake("completed", notFound: (1, 2), missed: [.init(songId: "1", title: "", artist: "", album: "", artworkStatus: "not_found", lyricsStatus: nil)]))
        #expect(missed.note == "No covers were found for 1 album and no lyrics for 2 songs." && missed.act == .songs)
        #expect(done(.fake("completed", waiting: 3)).note == "3 songs are left to check." && done(.fake("completed", waiting: 3)).act == .find("Find & Add"))
        #expect(done(.fake("completed", errors: 1)).isWarning && done(.fake("cancelled")).note == "Stopped early. What was done so far stays.")
        #expect(done(.fake("completed", replacing: true, keptChanged: 1)).note == "1 file changed after your review and was kept.")
    }

    @Test func namesUpgrades() {
        #expect(upgradeText("enqueued").status == "queued" && upgradeLabel("queued") == "Queued")
        #expect(upgradeText("already_scheduled").status == "queued" && upgradeText("already_lossless").status == "lossless")
        #expect(upgradeLabel(upgradeText("skipped_unmatched").status) == "Needs match")
        #expect(upgradeLabel("searching") == "Upgrading" && upgradeLabel("failed") == "Retry needed" && upgradeLabel("other") == "Unavailable")
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct UpgradeListTests {
    static func song(_ id: String, status: String? = nil) -> LowQualitySong {
        LowQualitySong(
            songId: id, title: "T\(id)", artist: "Ann", album: "Sea", format: "mp3", bitrateKbps: 128, durationSecs: 200, folderId: "f1",
            recordingMbid: "m1", hasMusicbrainzMatch: true, isOwnFolder: true, archivalEligible: true, activeUpgradeStatus: status)
    }

    @Test func moreSongsComeWhileScrolling() async {
        let server = FakeCare()
        let list = UpgradeList(server: server, folder: "f1") { _ in }
        server.low = .success(LowQualityReport(total: 3, items: ["1", "2"].map { Self.song($0) }))
        await list.load()
        server.low = .success(LowQualityReport(total: 3, items: ["2", "3"].map { Self.song($0) }))
        await list.more(after: Self.song("2"))
        #expect(list.songs.map(\.songId) == ["1", "2", "3"] && server.asked.last == "low f1 256 2 50")
        await list.more(after: Self.song("3"))
        #expect(server.asked.count == 2)
    }

    @Test func anotherFilterStartsAgain() async {
        let server = FakeCare()
        let list = UpgradeList(server: server, folder: nil) { _ in }
        server.low = .success(LowQualityReport(total: 1, items: [Self.song("1")]))
        await list.load()
        server.low = .failure(URLError(.timedOut))
        await list.show(.allLossy)
        #expect(list.songs.isEmpty && list.failure != nil && server.asked.last == "low - 320 0 50")
    }

    @Test func anUpgradeIsAskedForOnce() async {
        let server = FakeCare()
        var said: [String] = []
        let list = UpgradeList(server: server, folder: nil) { said.append($0) }
        async let first: Void = list.upgrade(Self.song("1"))
        async let second: Void = list.upgrade(Self.song("1"))
        _ = await (first, second)
        #expect(server.asked == ["upgrade 1"] && list.status(of: Self.song("1")) == "queued" && said.count == 1)
        #expect(list.status(of: Self.song("2", status: "searching")) == "searching")
    }
}
