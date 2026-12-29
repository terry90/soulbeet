import Foundation
import Observation
import SoulbeetCore

/// Adds similar songs when the queue runs low, by the same rules as Soulbeet's website.
@MainActor
@Observable
final class Endless {
    private static let mostRecent = 10
    /// More would only make the question longer.
    private static let mostHeard = 500

    private(set) var isLooking = false
    /// For the song that plays now.
    private(set) var foundNothing = false
    /// Nothing more was found, and none of its songs is left.
    var isOut: Bool { foundNothing && player.queue.endlessStart == player.queue.entries.count }
    var isPaused: Bool { player.queue.repeatMode != .off }

    @ObservationIgnored private var asking: (task: Task<Bool, Never>, generation: Int)?
    @ObservationIgnored private var waitUntil = 0.0
    /// The music waits for the answer, which matters more than Undo.
    @ObservationIgnored private var isUrgent = false
    /// The latest first.
    @ObservationIgnored private var played: [String] = []
    @ObservationIgnored private var skipped: [String] = []
    /// What played or was suggested since the app was opened. The latest last.
    @ObservationIgnored private var heard: [String] = []
    @ObservationIgnored private var last: (songID: String, seconds: Double, duration: Double)?

    private let player: PlayerService
    private let library: LibraryStore
    private let choices: () -> FfiEndlessSettings
    private let clock: () -> Double
    private let core: () -> (any SessionCore)?

    init(
        player: PlayerService, library: LibraryStore, choices: @escaping () -> FfiEndlessSettings,
        clock: @escaping () -> Double = { Double(runningMilliseconds()) / 1000 }, core: @escaping () -> (any SessionCore)?
    ) {
        self.player = player
        self.library = library
        self.choices = choices
        self.clock = clock
        self.core = core
        player.askForMore = { [weak self] in self?.more() }
        player.observe { [weak self] in self?.received($0) }
        follow({ [weak self] in self?.choices() }) { [weak self] in
            if $0.enabled { self?.check() } else { self?.player.removeEndless() }
        }
        follow({ [weak self] in self.map { $0.player.cleared == nil } }) { [weak self] in if $0 { self?.check() } }
    }

    /// Other songs instead of those that did not play yet.
    func refresh() {
        guard canAdd else { return }
        player.removeEndless()
        waitUntil = 0
        foundNothing = false
        _ = find()
    }

    /// Call when the account changes.
    func close() {
        played = []
        skipped = []
        heard = []
        last = nil
        foundNothing = false
        waitUntil = 0
    }

    // MARK: When

    private var canAdd: Bool { choices().enabled && !isPaused && player.queue.current != nil }

    private func received(_ change: PlayerService.Change) {
        if case .song = change {
            if let last { note(last) }
            foundNothing = false
        }
        last = player.currentSong.map { ($0.id, player.position, player.duration) }
        check()
    }

    private func note(_ song: (songID: String, seconds: Double, duration: Double)) {
        let isSkipped = song.duration > 5 && song.seconds < min(30, song.duration * 0.3)
        func put(_ id: String, first list: [String]) -> [String] { Array(([id] + list.filter { $0 != id }).prefix(Self.mostRecent)) }
        if isSkipped { skipped = put(song.songID, first: skipped) } else { played = put(song.songID, first: played) }
        remember([song.songID])
    }

    private func remember(_ ids: [String]) { heard = (heard.filter { !ids.contains($0) } + ids).suffix(Self.mostHeard) }

    private func check() {
        // While Undo is possible, the old songs may come back.
        guard canAdd, player.isActive, asking == nil, !foundNothing, player.cleared == nil, clock() >= waitUntil,
            !player.hasMoreLeft(than: Int(choices().triggerRemaining))
        else { return }
        _ = find()
    }

    /// The music ended. Nil when there is nothing to wait for.
    private func more() -> Task<Bool, Never>? {
        guard canAdd, !foundNothing else { return nil }
        isUrgent = true
        return find()
    }

    // MARK: Looking

    private func find() -> Task<Bool, Never> {
        let generation = player.generation
        let old = asking
        if let old, old.generation == generation { return old.task }
        isLooking = true
        let task = Task {
            _ = await old?.task.value
            let isMore = await look(for: generation)
            if asking?.generation == generation {
                asking = nil
                isLooking = false
                isUrgent = false
            }
            return isMore
        }
        asking = (task, generation)
        return task
    }

    private func look(for generation: Int) async -> Bool {
        guard let core = core(), generation == player.generation, let playing = player.queue.current else { return false }
        let choices = choices()
        let queued = player.queue.entries.map(\.songID)
        let request = FfiEndlessRequest(
            recentPlayedIds: Array(([playing.songID] + played.filter { $0 != playing.songID }).prefix(Self.mostRecent)),
            recentSkippedIds: skipped, excludeSongIds: Array(Set(queued + heard).union(library.hidden)), feel: choices.feel,
            count: choices.batchSize, includeDiscovery: choices.includeDiscovery)
        let found: [FfiEndlessTrack]
        let songs: [FfiTrack]
        do {
            found = try await core.endlessNextWithOffline(req: request, offlineOnly: player.isOffline).tracks
            songs = try await library.songs(ids: found.map(\.songId))
        } catch {
            waitUntil = clock() + 15
            return false
        }
        // The listener may have decided something else meanwhile.
        guard generation == player.generation, canAdd, self.core() === core, player.cleared == nil || isUrgent else { return false }
        let known = Set(player.queue.entries.map(\.songID))
        let reasons = Dictionary(found.map { ($0.songId, $0.reasonLabel) }) { first, _ in first }
        let new = songs.filter { !known.contains($0.id) && player.canPlay($0.id) }
        guard !new.isEmpty else {
            if player.queue.current == playing { foundNothing = true }
            return false
        }
        remember(new.map(\.id))
        player.addEndless(new.map { ($0, reasons[$0.id] ?? "") })
        return true
    }
}
