import Foundation
import Observation
import SoulbeetCore
import UIKit

/// A song on its way to this phone.
struct LoadingSong: Identifiable, Equatable {
    let song: FfiTrack
    /// The download it belongs to.
    let target: FfiPinTarget
    /// In bytes. Only a guess when the server converts the song. Nil when nobody knows.
    let size: Int64?
    let isConverted: Bool
    var id: String { song.id }
}

extension FfiPinTarget {
    /// Stands for all seasonal mixes. The core keeps it with the library, also between two seasons.
    static let seasonalMixes = FfiPinTarget.seasonalPack(slug: "")

    /// Chosen in the settings. Loads on Wi-Fi only, and follows what the server has.
    var isAutomatic: Bool { self == .starred || isMix }

    var isMix: Bool {
        switch self {
        case .weeklyRadar, .driveMix, .seasonalPack: true
        default: false
        }
    }
}

/// Loads what the user wants to keep on this phone, as many songs at a time as the user chose.
/// The core knows what is kept and which songs are missing, also after a restart.
@MainActor
@Observable
final class DownloadService {
    enum Progress: Equatable {
        /// Its turn has not come, or nothing loads right now.
        case waiting(missing: Int)
        case loading(done: Int, of: Int)
        /// Songs that failed. The core allows another try later, and `download(_:)` at once.
        case incomplete(missing: Int)
        case complete
    }

    /// Why nothing loads although songs are missing.
    enum Pause: Equatable { case offline, needsWiFi, phoneFull, limitReached }

    private static let reserve: Int64 = 1_000_000_000

    private(set) var pause: Pause?
    private(set) var collections: [FfiPinTarget: Progress] = [:]
    /// Every song on this phone.
    private(set) var songIDs: Set<String> = []
    private(set) var stats: FfiCacheStats?
    private(set) var loading: [LoadingSong] = []
    /// How many songs are still on their way. A song that failed is not.
    private(set) var remaining = 0
    /// After each song that was saved.
    @ObservationIgnored var onSaved: (FfiTrack) -> Void = { _ in }
    /// Whether favorites or a mix download by themselves.
    func keeps(_ target: FfiPinTarget) -> Bool { collections[target] != nil }
    /// Until the app is closed. What downloads by itself waits for Wi-Fi anyway.
    var usesMobileData = false { didSet { start() } }

    /// The switch whose last change failed.
    private(set) var notSaved: FfiPinTarget?
    /// The switches that went off since the start. A sync that began before may still know them as on.
    private var turnedOff: Set<FfiPinTarget> = []

    /// Wakes the round that runs.
    private var change: AsyncStream<Void>.Continuation?
    /// As of the last look after a sync, to see which hearts are gone.
    private var favorites: Set<String>?
    private var running: Task<Void, Never>?
    private var runAgain = false
    private var retry: Task<Void, Never>?
    private var reads = 0

    private var isOnScreen = true
    /// The app left the screen during these songs, so iOS may have cut them off.
    private var mayBreakOff: Set<String> = []
    private var triedAgain: Set<String> = []
    private var extraTime = UIBackgroundTaskIdentifier.invalid

    /// The next song did not fit below the limit. The core asks for none until there is room, also after a restart.
    private var isFull: Bool {
        get { defaults.bool(forKey: "downloadsAreFull") }
        set { if newValue != isFull { defaults.set(newValue, forKey: "downloadsAreFull") } }
    }

    private let session: SessionService
    private let connection: Connection
    private let library: LibraryStore
    private let defaults: UserDefaults
    private let freeSpace: () -> Int64
    private let now: () -> Date
    private let storage: DownloadStorage

    init(
        session: SessionService, connection: Connection, library: LibraryStore, defaults: UserDefaults = .standard,
        storage: DownloadStorage = CoreStore().storage,
        freeSpace: @escaping () -> Int64 = { DownloadService.freeSpaceOnThisPhone }, now: @escaping () -> Date = { .now }
    ) {
        self.session = session
        self.connection = connection
        self.library = library
        self.defaults = defaults
        self.freeSpace = freeSpace
        self.now = now
        self.storage = storage
        follow({ [weak self] in self.map { [$0.connection.isOnline, $0.connection.isLimited] } }) { [weak self] _ in
            self?.start()
        }
        follow({ [weak self] in self?.connection.settings.concurrentDownloads }) { [weak self] _ in self?.change?.yield() }
    }

    // MARK: What the user asks for

    /// Also tries again what failed before.
    func download(_ target: FfiPinTarget) async throws {
        guard let core = library(isOpenFor: nil) else { return }
        _ = try await core.pin(target: target)
        await refresh()
    }

    /// Deletes the songs that no other download needs.
    func remove(_ target: FfiPinTarget) async throws {
        guard let core = library(isOpenFor: nil) else { return }
        _ = try await core.unpin(target: target)
        // Away from Wi-Fi, favorites and mixes would not find out that there is room again.
        if try await core.clearUnpinnedCache() > 0 { isFull = false }
        await refresh()
    }

    /// For favorites and mixes.
    func choose(_ target: FfiPinTarget, _ on: Bool) async {
        notSaved = nil
        do { try await setKeeps(target, on) } catch { notSaved = target }
    }

    func setKeeps(_ target: FfiPinTarget, _ on: Bool) async throws {
        guard let core = library(isOpenFor: nil) else { return }
        if on { turnedOff.remove(target) } else { turnedOff.insert(target) }
        do { try await setKeeps(target, on, core) } catch {
            turnedOff.remove(target)
            throw error
        }
    }

    private func setKeeps(_ target: FfiPinTarget, _ on: Bool, _ core: any SessionCore) async throws {
        if target == .seasonalMixes, !on {
            for season in try await seasons(core) { _ = try await core.unpin(target: season) }
        }
        guard on else { return try await remove(target) }
        _ = try await core.pin(target: target)
        if target == .seasonalMixes { await followSeasons(core) }
        if target.isMix { contents[key(target)] = await content(of: target) }
        await refresh()
    }

    /// In GB. Throws and keeps the old limit when the music on this phone needs more.
    func setLimit(_ limit: Int?) async throws {
        guard let core = library(isOpenFor: nil) else { return }
        var policy = try await core.cachePolicy()
        let isHigher = AppSettings.maxBytes(limit: limit) > policy.maxBytes
        policy.maxBytes = AppSettings.maxBytes(limit: limit)
        try await core.setCachePolicy(policy: policy)
        if isHigher { isFull = false }
        connection.settings.musicLimit = limit
        await refresh()
    }

    /// Reads everything again, then goes on. Call at the start and after every sync.
    func refresh(afterSync: Bool = false) async {
        await read()
        await followHearts(afterSync: afterSync)
        if afterSync { await followMixes() }
        start()
    }

    /// Deletes the songs whose heart is gone. Only a sync makes that final: the server may refuse the change.
    private func followHearts(afterSync: Bool) async {
        guard keeps(.starred), let core = library(isOpenFor: nil) else { return favorites = nil }
        guard let now = try? await Set(library.songs(in: .starred).map(\.id)), library(isOpenFor: core) != nil else {
            return
        }
        let gone = favorites?.subtracting(now) ?? []
        if afterSync || favorites == nil { favorites = now }
        guard afterSync, !gone.isEmpty, await isKept(.starred, core) else { return }
        guard await pinAgain(.starred, core) else { return }
        _ = try? await core.clearUnpinnedCache()
        await read()
    }

    /// The core notices only when something is pinned again that a song is gone from it. What the user turned off in the
    /// meantime stays off.
    private func pinAgain(_ target: FfiPinTarget, _ core: any SessionCore) async -> Bool {
        guard !isTurnedOff(target), (try? await core.pin(target: target)) != nil else { return false }
        guard isTurnedOff(target) else { return true }
        _ = try? await core.unpin(target: target)
        return false
    }

    private func isTurnedOff(_ target: FfiPinTarget) -> Bool {
        if case .seasonalPack = target, turnedOff.contains(.seasonalMixes) { return true }
        return turnedOff.contains(target)
    }

    // MARK: Mixes

    /// What was in each mix when its old songs were deleted the last time.
    private var contents: [String: String] {
        get { defaults.dictionary(forKey: "mixContents") as? [String: String] ?? [:] }
        set { defaults.set(newValue, forKey: "mixContents") }
    }

    private func key(_ mix: FfiPinTarget) -> String {
        if case .seasonalPack(let slug) = mix { "seasonal \(slug)" } else { "\(mix)" }
    }

    /// Nil while the mix is empty: the server may be writing it anew.
    private func content(of mix: FfiPinTarget) async -> String? {
        guard let songs = try? await library.songs(in: mix) else { return nil }
        if songs.isEmpty { return mix == .driveMix ? "day \(Int(now().timeIntervalSince1970 / 86_400))" : nil }
        return Set(songs.map(\.id)).sorted().joined(separator: " ")
    }

    /// Deletes the songs that are no longer in a mix, once the new ones are here or need the room.
    private func followMixes() async {
        guard let core = library(isOpenFor: nil) else { return }
        if keeps(.seasonalMixes) { await followSeasons(core) }
        var isCleaning = false
        for mix in (try? await core.listPinnedTargets().map(\.target)) ?? [] where mix.isMix {
            guard let content = await content(of: mix), content != contents[key(mix)] else { continue }
            // `collections` can be a moment old, and the old songs would go too early.
            guard let pending = try? await core.pendingManualPinTracks(target: mix), pending.missing.isEmpty || isFull,
                library(isOpenFor: core) != nil
            else { continue }
            guard await pinAgain(mix, core) else { continue }
            contents[key(mix)] = content
            isCleaning = true
        }
        if isCleaning { _ = try? await core.clearUnpinnedCache() }
        await read()
    }

    private func seasons(_ core: any SessionCore) async throws -> [FfiPinTarget] {
        try await core.listPinnedTargets().map(\.target).filter {
            if case .seasonalPack(let slug) = $0 { !slug.isEmpty } else { false }
        }
    }

    /// Adds the mixes of a new season, and removes those that are over.
    private func followSeasons(_ core: any SessionCore) async {
        guard let playlists = try? await library.playlists(), !playlists.isEmpty, let kept = try? await seasons(core),
            library(isOpenFor: core) != nil
        else { return }
        let current = playlists.filter { $0.kind == "seasonal" }.compactMap(\.slug).filter { !$0.isEmpty }.map { FfiPinTarget.seasonalPack(slug: $0) }
        for season in current where !kept.contains(season) { _ = await pinAgain(season, core) }
        let over = kept.filter { !current.contains($0) }
        guard !over.isEmpty else { return }
        for season in over {
            _ = try? await core.unpin(target: season)
            contents[key(season)] = nil
        }
        _ = try? await core.clearUnpinnedCache()
    }

    /// Before the library closes. The core finishes the songs it is loading, but a closed library takes none.
    func stop() {
        reads += 1
        retry?.cancel()
        favorites = nil
        turnedOff = []
        notSaved = nil
        isFull = false
        collections = [:]
        songIDs = []
        loading = []
        remaining = 0
        stats = nil
        pause = nil
    }

    func screenChanged(isOnScreen: Bool) {
        self.isOnScreen = isOnScreen
        if isOnScreen {
            triedAgain = []
            endExtraTime()
        } else if !loading.isEmpty {
            mayBreakOff.formUnion(loading.map(\.id))
            endExtraTime()
            extraTime = UIApplication.shared.beginBackgroundTask { [weak self] in
                MainActor.assumeIsolated { self?.endExtraTime() }
            }
        }
    }

    // MARK: Loading

    private func start() {
        guard running == nil else { return runAgain = true }
        running = Task {
            repeat {
                runAgain = false
                await loadMissing()
            } while runAgain
            running = nil
            endExtraTime()
            await planRetry()
        }
    }

    /// One pass through everything that is missing.
    private final class Round {
        let core: any SessionCore
        var targets: ArraySlice<FfiPinTarget>
        var target: FfiPinTarget?
        /// The songs of `target` whose turn has not come.
        var due: ArraySlice<String> = []
        /// A song can be in several downloads.
        var asked: Set<String> = []
        var active = 0
        /// Nothing new begins. What loads may finish.
        var isStopped = false
        var pause: Pause?

        init(core: any SessionCore, targets: [FfiPinTarget]) {
            self.core = core
            self.targets = targets[...]
        }

        func stop(_ pause: Pause? = nil) {
            isStopped = true
            self.pause = self.pause ?? pause
        }
    }

    private func loadMissing() async {
        guard let core = library(isOpenFor: nil), case .signedIn = session.state else { return }
        let round = Round(core: core, targets: await targets(core))
        let (changes, change) = AsyncStream.makeStream(of: Void.self, bufferingPolicy: .bufferingNewest(1))
        self.change = change
        var next = changes.makeAsyncIterator()
        while true {
            while round.active < connection.settings.concurrentDownloads, let song = await nextSong(in: round) {
                begin(song, in: round)
            }
            guard round.active > 0 else { break }
            // A song is done, or the user chose another number.
            await next.next(isolation: #isolation)
        }
        self.change = nil
        await read()
        guard library(isOpenFor: core) != nil else { return }
        pause = round.pause ?? (isFull && collections.values.contains { $0 != .complete } ? .limitReached : nil)
    }

    /// The core lists the newest first. Favorites come after everything the user chose, and mixes after them.
    private func targets(_ core: any SessionCore) async -> [FfiPinTarget] {
        let targets = (try? await core.listPinnedTargets().map(\.target)) ?? []
        return targets.reversed().filter { !$0.isAutomatic } + targets.filter { $0 == .starred } + targets.filter(\.isMix)
    }

    private func nextSong(in round: Round) async -> LoadingSong? {
        let core = round.core
        while !round.isStopped {
            guard let target = round.target, !round.due.isEmpty else {
                guard let target = round.targets.popFirst() else { return nil }
                round.target = target
                let due = (try? await core.pendingManualPinTracks(target: target).due) ?? []
                round.due = due.filter { !round.asked.contains($0) }[...]
                continue
            }
            guard library(isOpenFor: core) != nil, case .signedIn = session.state else {
                round.stop()
                break
            }
            if target.isAutomatic, connection.isOnline, connection.isLimited {
                round.due = []
                continue
            }
            if let reason = reasonToWait {
                round.stop(reason)
                break
            }
            guard await isKept(target, core) else {
                round.due = []
                continue
            }
            guard let id = round.due.popFirst(), round.asked.insert(id).inserted else { continue }
            // The library can have lost the song since.
            guard let song = try? await library.songs(ids: [id]).first, !round.isStopped else { continue }
            let isConverted = !playsDirectly(suffix: song.suffix)
            return LoadingSong(
                song: song, target: target,
                // 320 kbps are 40 kB per second.
                size: isConverted ? song.durationSecs * 40_000 : song.sizeBytes, isConverted: isConverted)
        }
        return nil
    }

    private func begin(_ song: LoadingSong, in round: Round) {
        round.active += 1
        loading.append(song)
        if !isOnScreen { mayBreakOff.insert(song.id) }
        pause = nil
        isFull = false
        Task {
            await read()
            await load(song, in: round)
            loading.removeAll { $0.id == song.id }
            mayBreakOff.remove(song.id)
            await read()
            round.active -= 1
            change?.yield()
        }
    }

    private func load(_ entry: LoadingSong, in round: Round) async {
        let core = round.core
        do {
            // "pinned" would keep the song by itself, also after its album is removed.
            _ = try await core.downloadTrack(
                trackId: entry.id, profile: entry.isConverted ? mp3Fallback(.original) : .losslessFlac,
                pinned: false, pinSource: nil)
        } catch {
            return await failed(entry, error, in: round)
        }
        guard library(isOpenFor: core) != nil else { return round.stop() }
        onSaved(entry.song)
        // Removed in the meantime.
        if await !isKept(entry.target, core) { _ = try? await core.clearUnpinnedCache() }
    }

    private func failed(_ entry: LoadingSong, _ error: any Error, in round: Round) async {
        let core = round.core
        guard library(isOpenFor: core) != nil else { return round.stop() }
        if case FfiError.AudioStorageFull = error {
            isFull = true
            return round.stop(.limitReached)
        }
        if mayBreakOff.contains(entry.id), triedAgain.insert(entry.id).inserted, await isKept(entry.target, core) {
            // The core would wait 15 minutes. Asking again allows it now.
            _ = try? await core.pin(target: entry.target)
            runAgain = true
            return
        }
        // The core notes a song that failed. If it did not, the server gave no answer.
        guard let pending = try? await core.pendingManualPinTracks(target: entry.target), pending.due.contains(entry.id) else {
            return
        }
        round.stop(.offline)
    }

    // MARK: What Activity shows

    /// How many bytes of each song that loads are here.
    func arrived() async -> [String: Int64] {
        let sizes = await Task.detached { [storage] in storage.unfinishedSongs() }.value
        return Dictionary(uniqueKeysWithValues: loading.compactMap { entry in
            sizes[DownloadStorage.partName(of: entry.id)].map { (entry.id, $0) }
        })
    }

    struct Line: Equatable {
        /// In the order they will load.
        var waiting: [FfiTrack] = []
        var waitingCount = 0
        var failed: [FfiTrack] = []
        var failedCount = 0
        /// Downloading these again is another try.
        var failedTargets: [FfiPinTarget] = []
        var isEmpty: Bool { waitingCount == 0 && failedCount == 0 }
    }

    /// The songs that are missing but do not load right now, with details for the first ones.
    func line(most: Int) async -> Line {
        guard let core = library(isOpenFor: nil) else { return Line() }
        var line = Line()
        var seen = Set(loading.map(\.id))
        var (waiting, failed): ([String], [String]) = ([], [])
        for target in await targets(core) {
            guard let pending = try? await core.pendingManualPinTracks(target: target) else { continue }
            let due = Set(pending.due)
            let missing = pending.missing.filter { seen.insert($0).inserted }
            waiting += missing.filter(due.contains)
            failed += missing.filter { !due.contains($0) }
            if pending.missing.contains(where: { !due.contains($0) }) { line.failedTargets.append(target) }
        }
        line.waitingCount = waiting.count
        line.failedCount = failed.count
        line.waiting = (try? await library.songs(ids: Array(waiting.prefix(most)))) ?? []
        line.failed = (try? await library.songs(ids: Array(failed.prefix(most)))) ?? []
        return line
    }

    private var reasonToWait: Pause? {
        // The core gets the music server's details with the first sync.
        if !connection.isOnline || !session.isConnected { return .offline }
        if connection.isLimited, !usesMobileData { return .needsWiFi }
        if freeSpace() < Self.reserve { return .phoneFull }
        return nil
    }

    private func isKept(_ target: FfiPinTarget, _ core: any SessionCore) async -> Bool {
        (try? await core.listPinnedTargets().contains { $0.target == target }) ?? true
    }

    private func planRetry() async {
        retry?.cancel()
        guard let core = library(isOpenFor: nil), case .signedIn = session.state else { return }
        var wait: TimeInterval?
        if let date = try? await core.nextPinRetryAt() {
            wait = max(1, Date(timeIntervalSince1970: TimeInterval(date)).timeIntervalSinceNow)
        }
        // iOS says there is a network, so nothing else would tell that the server is back.
        if pause == .offline, connection.isOnline { wait = min(wait ?? 60, 60) }
        guard let wait else { return }
        retry = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(wait)) } catch { return }
            await self?.refresh()
        }
    }

    // MARK: Reading

    /// The open library, if it is still this one. Without an argument, whichever is open.
    private func library(isOpenFor core: (any SessionCore)?) -> (any SessionCore)? {
        switch session.state {
        case .signedIn, .ended: core == nil || core === session.core ? session.core : nil
        default: nil
        }
    }

    private func read() async {
        guard let core = library(isOpenFor: nil) else { return }
        reads += 1
        let mine = reads
        guard let targets = try? await core.listPinnedTargets().map(\.target),
            let files = try? await core.listOfflineTracks(), let stats = try? await core.cacheStats()
        else { return }
        var collections: [FfiPinTarget: Progress] = [:]
        // A song can be in several downloads.
        var due: Set<String> = []
        for target in targets {
            guard let pending = try? await core.pendingManualPinTracks(target: target) else {
                collections[target] = self.collections[target]
                continue
            }
            due.formUnion(pending.due)
            collections[target] = await progress(of: target, pending)
        }
        // A newer one, or another account.
        guard mine == reads, library(isOpenFor: core) != nil else { return }
        self.collections = collections
        self.stats = stats
        remaining = due.union(loading.map(\.id)).count
        let songIDs = Set(files.map(\.trackId))
        if self.songIDs != songIDs { self.songIDs = songIDs }
    }

    private func progress(of target: FfiPinTarget, _ pending: FfiPendingPin) async -> Progress {
        let missing = pending.missing.count
        if missing == 0 { return .complete }
        if loading.contains(where: { $0.target == target }) {
            let all = (try? await library.songs(in: target)).map { Set($0.map(\.id)).count } ?? missing
            return .loading(done: max(0, all - missing), of: max(all, missing))
        }
        return pending.due.isEmpty ? .incomplete(missing: missing) : .waiting(missing: missing)
    }

    // MARK: The phone

    /// The room that is left. Nil when iOS did not say.
    var available: UInt64? {
        let space = freeSpace()
        return space == .max ? nil : UInt64(max(0, space))
    }

    private func endExtraTime() {
        guard extraTime != .invalid else { return }
        UIApplication.shared.endBackgroundTask(extraTime)
        extraTime = .invalid
    }

    nonisolated static var freeSpaceOnThisPhone: Int64 {
        let values = try? URL.applicationSupportDirectory.resourceValues(
            forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        // Unknown must not block downloads. The core reports a full phone by itself.
        return values?.volumeAvailableCapacityForImportantUsage ?? .max
    }
}
