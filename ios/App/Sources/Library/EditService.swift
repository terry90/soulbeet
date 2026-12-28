import Foundation
import Observation
import SoulbeetCore

/// Hearts, ratings, Keep and Drop. The core changes the library on this phone at once and tells the server when it can.
@MainActor
@Observable
final class EditService {
    /// What the user has to know before a change.
    enum Question: Equatable {
        /// The server deletes songs with one star, or may do so when that is not certain.
        case oneStar(FfiTrack, isCertain: Bool)
        /// A heart on a Discovery song also keeps it.
        case keepsSong(FfiTrack)
    }

    private enum Outcome { case saved, alreadyDecided, failed }

    private(set) var question: Question?
    /// Hidden, but not dropped yet: Undo is still possible.
    private(set) var dropped: FfiTrack?
    /// Refused changes are told only when somebody can read it.
    @ObservationIgnored var isOnScreen = true
    /// The song is gone from the library on this phone.
    @ObservationIgnored var onDropped: (String) -> Void = { _ in }

    private var known: [String: Pick] = [:]
    private var waiting: [WaitingSong] = []
    /// What the user just set. The songs in the lists are older.
    private var hearts: [String: Bool] = [:]
    private var ratings: [String: Int] = [:]

    @ObservationIgnored private var last: Task<Outcome, Never>?
    @ObservationIgnored private var running = 0
    @ObservationIgnored private var ratingTurn = 0
    @ObservationIgnored private var undoTimer: Task<Void, Never>?
    @ObservationIgnored private var sending: Task<Void, Never>?

    private let library: LibraryStore
    private let defaults: UserDefaults
    private let undoTime: Duration
    private let answerLimit: Duration
    private let tell: (String) -> Void
    private let core: () -> (any SessionCore)?
    private static let explainedKey = "explainedThatHeartsKeep"

    init(
        library: LibraryStore, defaults: UserDefaults = .standard, undoTime: Duration = .seconds(5),
        answerLimit: Duration = .seconds(2), tell: @escaping (String) -> Void,
        core: @escaping () -> (any SessionCore)?
    ) {
        self.library = library
        self.defaults = defaults
        self.undoTime = undoTime
        self.answerLimit = answerLimit
        self.tell = tell
        self.core = core
    }

    // MARK: What a song has

    func isHearted(_ song: FfiTrack) -> Bool { hearts[song.id] ?? song.starred }
    func rating(of song: FfiTrack) -> Int { ratings[song.id] ?? Int(song.userRating) }

    /// Nil when there is nothing to decide. Seasonal songs stay until their season ends.
    func pick(for song: FfiTrack) -> Pick? { song.isDiscovery && !song.isSeasonal ? known[song.id] : nil }

    /// The new songs to review. Without the one that is about to be dropped.
    var deck: [WaitingSong] { waiting.filter { !library.hidden.contains($0.song.id) } }

    /// Call when the library changed.
    func refresh() async {
        await readPicks()
        guard running == 0 else { return }
        if !hearts.isEmpty { hearts = [:] }
        if !ratings.isEmpty { ratings = [:] }
    }

    private func readPicks() async {
        guard let core = core(), let rows = try? await core.listDiscoveryTriage(pendingOnly: true) else { return }
        let new = picks(rows)
        if new != known { known = new }
        guard let found = try? await core.getTracksByIds(ids: rows.compactMap(\.songId)) else { return }
        let songs = Dictionary(found.map { ($0.id, $0) }) { first, _ in first }
        let deck = rows.compactMap { row -> WaitingSong? in
            // The same songs that `pick(for:)` has something to say about.
            guard let song = row.songId.flatMap({ songs[$0] }), new[song.id]?.id == row.id, pick(for: song) != nil else { return nil }
            return WaitingSong(row: row, song: song)
        }
        if deck != waiting { waiting = deck }
    }

    // MARK: Hearts and ratings

    func setHeart(_ song: FfiTrack, _ on: Bool) async {
        if on, song.isDiscovery, known[song.id] != nil, !defaults.bool(forKey: Self.explainedKey) {
            question = .keepsSong(song)
        } else {
            await saveHeart(song, on)
        }
    }

    /// 0 takes the rating away.
    func rate(_ song: FfiTrack, _ stars: Int) async {
        ratingTurn += 1
        let turn = ratingTurn
        if stars == 1, await waitingPick(song.id) == nil {
            let rule = await oneStarRule()
            // Another star was tapped while the server was asked.
            guard turn == ratingTurn else { return }
            guard rule == false else { return question = .oneStar(song, isCertain: rule == true) }
        }
        await saveRating(song, stars)
    }

    func answer(_ isYes: Bool) async {
        guard let asked = question else { return }
        question = nil
        guard isYes else { return }
        switch asked {
        case .oneStar(let song, _):
            await saveRating(song, 1)
        case .keepsSong(let song):
            defaults.set(true, forKey: Self.explainedKey)
            await saveHeart(song, true)
        }
    }

    /// Whether one star deletes a library song. Nil when nobody could tell in time.
    func oneStarRule() async -> Bool? {
        guard let core = core() else { return nil }
        if let rule = core.oneStarDeletion() { return rule }
        await within(answerLimit) { _ = try await core.refreshOneStarDeletion() }
        return core.oneStarDeletion()
    }

    private func saveHeart(_ song: FfiTrack, _ on: Bool) async {
        hearts[song.id] = on
        let outcome = await change(song) {
            on ? .star(songId: song.id, discoveryTrackId: $0) : .unstar(songId: song.id, discoveryTrackId: $0)
        }
        if outcome == .failed, hearts[song.id] == on { hearts[song.id] = nil }
    }

    @discardableResult private func saveRating(_ song: FfiTrack, _ stars: Int) async -> Outcome {
        ratings[song.id] = stars
        let outcome = await change(song) { .rate(songId: song.id, rating: UInt8(stars), discoveryTrackId: $0) }
        if outcome == .failed, ratings[song.id] == stars { ratings[song.id] = nil }
        return outcome
    }

    /// Out of the listener's mixes, while the file stays for others. Whoever calls this has asked already.
    func hide(_ song: FfiTrack) async {
        if isHearted(song) { await saveHeart(song, false) }
        if await saveRating(song, 1) == .saved { tell("“\(song.title)” is hidden from your mixes.") }
    }

    // MARK: Discovery songs

    func keep(_ song: FfiTrack) async {
        let outcome = await change(song, isDecision: true) {
            .keep(songId: song.id, discoveryTrackId: $0, targetFolderId: nil)
        }
        if outcome == .saved { tell("“\(song.title)” stays in your library.") }
    }

    /// The button says what it does, so it does not ask first.
    func favoriteAndKeep(_ song: FfiTrack) async {
        hearts[song.id] = true
        let outcome = await change(song, isDecision: true) { .star(songId: song.id, discoveryTrackId: $0) }
        if outcome == .saved {
            tell("“\(song.title)” stays in your library.")
        } else if hearts[song.id] == true {
            hearts[song.id] = nil
        }
    }

    /// Hides the song at once. Nothing is sent or saved while Undo is offered.
    func drop(_ song: FfiTrack) {
        guard !library.hidden.contains(song.id) else { return }
        send()
        library.hidden.insert(song.id)
        dropped = song
        undoTimer = Task {
            do { try await Task.sleep(for: undoTime) } catch { return }
            send()
        }
    }

    func undoDrop() {
        guard let song = dropped else { return }
        undoTimer?.cancel()
        dropped = nil
        library.hidden.remove(song.id)
    }

    /// Call when Undo is no longer possible, because the app leaves the screen or the library closes.
    func sendDrop() async {
        send()
        await sending?.value
    }

    /// Call before the library closes.
    func close() async {
        await sendDrop()
        // The next account must not see them.
        known = [:]
        waiting = []
        hearts = [:]
        ratings = [:]
        question = nil
    }

    private func send() {
        guard let song = dropped else { return }
        undoTimer?.cancel()
        dropped = nil
        let previous = sending
        sending = Task {
            await previous?.value
            // Never confirmed, so the server cannot delete a song that became part of the library.
            let outcome = await change(song, isDecision: true) {
                .drop(songId: song.id, discoveryTrackId: $0, confirmDelete: false)
            }
            if outcome == .saved { onDropped(song.id) }
            library.hidden.remove(song.id)
        }
    }

    // MARK: Sending

    /// One after the other, so that the last tap wins. A decision needs a song that still waits for one.
    private func change(
        _ song: FfiTrack, isDecision: Bool = false, _ edit: @escaping (String?) -> FfiOutboxMutation
    ) async -> Outcome {
        let previous = last
        running += 1
        let task = Task { () -> Outcome in
            _ = await previous?.value
            guard let core = core() else { return .failed }
            let pick = await waitingPick(song.id)
            if isDecision, pick == nil { return .alreadyDecided }
            do {
                _ = try await core.enqueueMutation(mutation: edit(pick))
                return .saved
            } catch {
                return .failed
            }
        }
        last = task
        let outcome = await task.value
        running -= 1
        switch outcome {
        case .saved:
            await readPicks()
            sendWaiting()
        case .alreadyDecided:
            await readPicks()
            tell("“\(song.title)” no longer waits for a decision.")
        case .failed:
            tell("Your change could not be saved.")
        }
        library.changed()
        return outcome
    }

    /// Asked again for every change: another device may have decided since.
    private func waitingPick(_ songID: String) async -> String? {
        guard let rows = try? await core()?.listDiscoveryTriage(pendingOnly: true) else { return nil }
        return picks(rows)[songID]?.id
    }

    /// Without a connection the change waits in the core, and the next sync sends it.
    private func sendWaiting() {
        guard let core = core() else { return }
        Task {
            _ = try? await core.drainOutbox()
            await tellRefused()
        }
    }

    /// The core took these changes back. It tells each one once.
    func tellRefused() async {
        guard isOnScreen, let core = core() else { return }
        let refusedHearts = (try? await core.takeRefusedHearts()) ?? []
        let refusedRatings = (try? await core.takeRefusedRatings()) ?? []
        let refusedDecisions = (try? await core.takeRefusedDecisions()) ?? []
        for heart in refusedHearts { hearts[heart.songId] = nil }
        for rating in refusedRatings { ratings[rating.songId] = nil }
        let texts =
            refusedHearts.map {
                $0.starred
                    ? "Your server did not add “\($0.title)” to your favorites."
                    : "Your server did not remove “\($0.title)” from your favorites."
            }
            + refusedRatings.map { "Your server did not save your rating of “\($0.title)”." }
            + refusedDecisions.map {
                $0.waitsAgain
                    ? "“\($0.title)” waits for your decision again."
                    : "Your server did not accept your decision about “\($0.title)”."
            }
        guard let first = texts.first else { return }
        await readPicks()
        library.changed()
        tell(texts.count == 1 ? first : "Your server did not accept \(texts.count) of your changes.")
    }
}
