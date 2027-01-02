import Foundation
import SoulbeetCore
import Testing
import Synchronization

@testable import Soulbeet

/// What happened, in order.
final class Journal: Sendable {
    private let lines = Mutex<[String]>([])
    var all: [String] { lines.withLock { $0 } }
    func add(_ line: String) { lines.withLock { $0.append(line) } }
}

final class FakeCore: SessionCore {
    struct Answers: Sendable {
        var bootstrap: Result<FfiClientBootstrap?, FfiError> = .success(.with(navidrome: .fake))
        var drain: Result<Void, FfiError> = .success(())
        var drainHangs = false
        /// The new session that comes with a new password.
        var password: Result<String?, FfiError> = .success("fresh")
        /// Runs while a request is on its way.
        var onTheWay: (@Sendable () async -> Void)?
        var summary: Result<FfiOutboxSummary, FfiError> = .success(
            FfiOutboxSummary(pendingCount: 0, deadLetterCount: 0, oldestPendingAt: nil, lastError: nil))
        var downloads = 0
        /// Used up one by one. After that, every sync works.
        var syncs: [Result<Void, FfiError>] = []
        var holdsSync = false
        var connectFails = false
        var songs: [FfiTrack] = []
        /// Whether lists of all songs and searches find them.
        var listsSongs = false
        var albums: [FfiAlbum] = []
        var artists: [FfiArtist] = []
        var playlists: [FfiPlaylist] = []
        /// Files by cover. A cover that is not here fails.
        var covers: [String: String] = [:]
        var holdsCovers = false
        /// How long the core takes to find a song, in milliseconds.
        var delays: [String: Int] = [:]
        /// Used up one by one, for any song.
        var sourceErrors: [FfiError] = []
        var saved: FfiPersistedPlaybackSession?
        var isDiscovery: Bool? = false
        var history: FfiDiscoveryHistory?
        var mixSettings: FfiDiscoveryMixSettings?
        var mixError: FfiError?
        var mixReadError: FfiError?
        var sentMixes: [(expected: FfiDiscoveryMixSettings, updated: FfiDiscoveryMixSettings)] = []
        var historyError: FfiError?
        var historyReadError: FfiError?
        var waiting: [FfiOutboxRow] = []
        var tiles: [FfiResumeTile] = []

        // Downloads
        var members: [FfiPinTarget: [String]] = [:]
        var pins: [FfiPinTarget] = []
        var files: Set<String> = []
        /// The music server knows the listener only by a cookie.
        var hasNoKey = false
        var insights = FfiLibraryInsights.empty
        /// Where songs come from, as a music server names it.
        var streams: URL?
        /// Used up one by one.
        var downloadErrors: [String: [FfiError]] = [:]
        /// Songs that failed a moment ago.
        var paused: Set<String> = []
        var holdsDownloads = false
        /// Only these are held.
        var heldSongs: Set<String> = []
        var maxBytes: UInt64 = 4_294_967_296
        var limitError: FfiError?
        var pinError: FfiError?
        var retryAt: Int64?

        // Hearts and ratings
        var triage: [FfiDiscoveryTrack] = []
        var editErrors: [FfiError] = []
        var oneStar: Bool?
        /// What the server says when it is asked.
        var oneStarOnServer: Bool?
        var oneStarHangs = false
        /// The setting itself, also while nobody would tell of a change.
        var oneStarRead: Bool?
        /// What is known after the next change. Without it, the change is saved.
        var oneStarRefusal: (error: FfiError, read: Bool?)?
        var refusedHearts: [RefusedHeart] = []
        var refusedRatings: [RefusedRating] = []
        var refusedDecisions: [FfiRefusedDecision] = []

        // What the account allows. Without it, the server gives no answer.
        var preferences: FfiLibraryPreferences? = FfiLibraryPreferences(acceptShares: true, lrclibWordTiming: false)
        var preferenceError: FfiError?
        /// Only for changes. They can arrive although the answer gets lost.
        var saveError: FfiError?
        var savesAnyway = false
        var holdsPreferences = false

        // Transfers
        var transfers = FfiTransferSnapshot.fake()
        var holdsTransfers = false
        var stopError: FfiError?
        /// The list from then on.
        var transfersAfterStop: FfiTransferSnapshot?

        // Notifications, the newest first
        var notifications: [FfiUserNotification] = []
        var holdsNotifications = false
        var notificationError: FfiError?
        var shares: [String: FfiShareBatchDetail] = [:]

        // Other devices
        /// Used up one by one. After that, every try works.
        var linkErrors: [FfiError] = []
        var reports: [FfiPlaybackSnapshot] = []
        var memberVolume: Bool?
        var commands: [FfiConnectCommand] = []
        var moved: [(to: String, music: FfiPlaybackSnapshot, id: String?)] = []
        var cannotSend = false
        /// Songs that only the server knows.
        var songsOnServer: [FfiTrack] = []
        var holdsLookups = false

        // The catalog
        /// By words, or by words and provider: "tide musicbrainz". Words that are not here fail.
        var catalog: [String: FfiRemoteCatalogResults] = [:]
        var catalogErrors: [String: any Error] = [:]
        /// How long the catalog takes for words, in milliseconds.
        var catalogDelays: [String: Int] = [:]
        /// Told at once, one after the other.
        var catalogParts: [String: [FfiRemoteCatalogResults]] = [:]
        var catalogListeners: [String: any CatalogSearchListener] = [:]
        /// By release. Those that are not here have none.
        var catalogCovers: [String: Result<Data, FfiError>] = [:]
        var holdsCatalogCovers = false
        var remoteAlbums: [String: FfiRemoteAlbumDetail] = [:]
        var remoteArtists: [String: FfiRemoteArtistDetail] = [:]
        /// Told before the whole page.
        var artistParts: [String: FfiRemoteArtistDetail] = [:]
        var holdsArtists = false
        /// Used up one by one.
        var albumErrors: [FfiError] = []
        var holdsAlbums = false
        /// Answers questions about previews. Without it, there is no answer.
        var clips: ClipServer?
        /// By title.
        var listed: [String: FfiTransferState] = [:]
        var directServices: Result<[FfiDirectService], FfiError> = .success([])
        var picks: [FakePick] = []
        /// By job.
        var waitingSources: [String: FfiPickFound] = [:]
        var matches: [String: FfiMatchChoices] = [:]
        var diagnoses: [String: FfiDiagnosis] = [:]
        /// Used up one by one.
        var matchErrors: [FfiError] = []
        var holdsMatches = false

        // Endless and radio
        /// Used up one by one. After that, nothing is similar.
        var similar: [Result<[String], FfiError>] = []
        var holdsEndless = false
        var endlessAsked: [FfiEndlessRequest] = []
        var endlessOffline: [Bool] = []
        var radio: Result<[String], FfiError> = .success([])
        var holdsRadio = false
        /// What the account says. A change is taken over.
        var endlessState = FfiEndlessState(settings: EndlessSettings.unknown, sync: .current)
        var endlessError: FfiError?
        var holdsEndlessSettings = false
        var endlessChanges: [EndlessChange] = []
    }

    struct EndlessChange: Equatable {
        let edit: FfiEndlessSettings?
        let replay: Bool
        let useLocal: Bool?
    }

    let journal: Journal
    fileprivate let state: Mutex<Answers>
    var answers: Answers {
        get { state.withLock { $0 } }
        set { state.withLock { $0 = newValue } }
    }

    private let listening = Mutex<(any TransferEventListener)?>(nil)
    var listener: (any TransferEventListener)? { listening.withLock { $0 } }

    let members = FakeMemberCore()
    var memberService: any MemberRemoteCore { members }

    private let hearing = Mutex<(any CoreEventListener)?>(nil)
    func hear(_ devices: [FfiConnectDevice], active: String? = nil, connected: Bool = true) {
        let state = FfiConnectState(connected: connected, devices: devices, activeDeviceId: active, snapshots: [:])
        hearing.withLock { $0 }?.onConnectStateChanged(state: state)
    }
    func hear(_ command: FfiConnectCommand, from id: String = "kitchen") {
        hearing.withLock { $0 }?.onConnectEvent(event: .command(fromDeviceId: id, command: command))
    }
    func hearMember(_ command: FfiMemberCommand) {
        hearing.withLock { $0 }?.onConnectEvent(event: .memberCommand(command: command))
    }
    func hear(_ music: FfiPlaybackSnapshot, from id: String = "kitchen") {
        hearing.withLock { $0 }?.onConnectEvent(event: .playbackUpdated(deviceId: id, snapshot: music))
    }

    init(_ journal: Journal = Journal(), answers: Answers = Answers()) {
        self.journal = journal
        state = Mutex(answers)
    }

    func setSoulbeetAuth(auth: FfiSoulbeetAuth) async throws {
        if case .sessionCookie(let token) = auth { journal.add("auth \(token)") }
    }

    func changePassword(currentPassword: String, newPassword: String) async throws -> String? {
        journal.add("password \(currentPassword) \(newPassword)")
        let answer = answers.password
        await answers.onTheWay?()
        return try answer.get()
    }

    func fetchBootstrap() async throws -> FfiClientBootstrap? {
        journal.add("bootstrap")
        let answer = answers.bootstrap
        await answers.onTheWay?()
        return try answer.get()
    }

    func setNavidromeCredentials(creds: FfiNavidromeCredentials) async throws { journal.add("navidrome") }

    func drainOutboxLast() async throws {
        journal.add("drain")
        // Like the core, this does not notice that nobody waits any more.
        if answers.drainHangs { try? await Task.detached { try await Task.sleep(for: .seconds(4)) }.value }
        try answers.drain.get()
    }

    func outboxSummary() async throws -> FfiOutboxSummary { try answers.summary.get() }

    func listOfflineTracks() async throws -> [FfiDownloadOutcome] {
        ((0..<answers.downloads).map(String.init) + answers.files.sorted()).map(Self.file)
    }

    private static func file(_ id: String) -> FfiDownloadOutcome {
        FfiDownloadOutcome(
            trackId: id, localPath: "", format: "flac", bitRate: nil, sizeBytes: 1, pinned: true,
            pinSource: nil, downloadedAt: 0, lastAccessedAt: 0)
    }

    // MARK: Downloads

    func pin(target: FfiPinTarget) async throws -> [String] {
        journal.add("pin \(target.name)")
        if let error = answers.pinError { throw error }
        return state.withLock { answers in
            let songs = answers.members[target] ?? []
            answers.pins.removeAll { $0 == target }
            answers.pins.append(target)
            answers.paused.subtract(songs)
            return songs.filter { !answers.files.contains($0) }
        }
    }

    func unpin(target: FfiPinTarget) async throws -> UInt64 {
        journal.add("unpin \(target.name)")
        state.withLock { answers in
            answers.pins.removeAll { $0 == target }
            answers.paused = []
        }
        return 0
    }

    func clearUnpinnedCache() async throws -> UInt64 {
        journal.add("clear unpinned")
        return state.withLock { answers in
            let kept = Set(answers.pins.flatMap { answers.members[$0] ?? [] })
            let before = answers.files.count
            answers.paused = []
            answers.files.formIntersection(kept)
            return UInt64(before - answers.files.count)
        }
    }

    func listPinnedTargets() async throws -> [FfiPinState] { answers.pins.map { FfiPinState(target: $0, pinnedAt: 0) } }

    func pendingManualPinTracks(target: FfiPinTarget) async throws -> FfiPendingPin {
        let answers = answers
        guard answers.pins.contains(target) else { return FfiPendingPin(missing: [], due: [], incomplete: false) }
        let missing = (answers.members[target] ?? []).filter { !answers.files.contains($0) }
        let due = missing.filter { !answers.paused.contains($0) }
        return FfiPendingPin(missing: missing, due: due, incomplete: due.count < missing.count)
    }

    func nextPinRetryAt() async throws -> Int64? { answers.retryAt }

    func downloadTrack(
        trackId: String, profile: FfiAudioQualityProfile, pinned: Bool, pinSource: String?
    ) async throws -> FfiDownloadOutcome {
        journal.add("download \(trackId) \(Self.name(profile)) \(pinned)")
        // Like the core, this does not notice that nobody waits any more.
        while answers.holdsDownloads || answers.heldSongs.contains(trackId) { try? await Task.detached { try await Task.sleep(for: .milliseconds(5)) }.value }
        try state.withLock { answers in
            if let error = answers.downloadErrors[trackId]?.first {
                answers.downloadErrors[trackId]?.removeFirst()
                switch error {
                case .Offline: break
                // No song fits any more.
                case .AudioStorageFull: answers.paused.formUnion(answers.members.values.joined())
                default: answers.paused.insert(trackId)
                }
                throw error
            }
            answers.files.insert(trackId)
        }
        return Self.file(trackId)
    }

    func cacheStats() async throws -> FfiCacheStats {
        let answers = answers
        return FfiCacheStats(
            totalAudioBytes: UInt64(answers.files.count), pinnedAudioBytes: UInt64(answers.files.count),
            unpinnedAudioBytes: 0, cachedTrackCount: UInt64(answers.files.count),
            pinnedTrackCount: UInt64(answers.files.count), totalCoverArtBytes: 0, cachedCoverArtCount: 0,
            maxAudioBytes: answers.maxBytes)
    }

    func cachePolicy() async throws -> FfiCachePolicy {
        FfiCachePolicy(
            maxBytes: answers.maxBytes, coverArtMaxBytes: 0, wifiOnlyAutoCache: true, prefetchQueueCount: 0,
            autoPinStarred: false, autoPinWeeklyRadar: false, autoPinActiveSeasonal: false, autoPinDriveMix: false)
    }

    /// Kept songs stay, so a limit below them is refused. A higher one tries again what did not fit.
    func setCachePolicy(policy: FfiCachePolicy) async throws {
        journal.add("limit \(policy.maxBytes)")
        try state.withLock { answers in
            if let error = answers.limitError { throw error }
            if policy.maxBytes > answers.maxBytes { answers.paused = [] }
            answers.maxBytes = policy.maxBytes
        }
    }

    private static func name(_ profile: FfiAudioQualityProfile) -> String {
        if case .customTranscode(let format, let rate) = profile { "\(format)\(rate)" } else { "original" }
    }

    // MARK: Endless

    func startRadio(seedSongId: String?, seedArtist: String?, limit: UInt32) async throws -> [FfiEndlessTrack] {
        journal.add("radio " + (seedSongId.map { "song \($0)" } ?? "artist \(seedArtist ?? "")") + " \(limit)")
        while answers.holdsRadio { try? await Task.sleep(for: .milliseconds(5)) }
        return try answers.radio.get().map { .fake($0) }
    }

    func syncEndlessSettings(
        previous: FfiEndlessSettings, edit: FfiEndlessSettings?, replay: Bool, useLocal: Bool?
    ) async throws -> FfiEndlessState {
        while answers.holdsEndlessSettings { try? await Task.sleep(for: .milliseconds(5)) }
        return try state.withLock {
            $0.endlessChanges.append(EndlessChange(edit: edit, replay: replay, useLocal: useLocal))
            if let error = $0.endlessError { throw error }
            if let edit { $0.endlessState.settings = edit }
            return $0.endlessState
        }
    }

    func endlessNextWithOffline(req: FfiEndlessRequest, offlineOnly: Bool) async throws -> FfiEndlessResponse {
        state.withLock {
            $0.endlessAsked.append(req)
            $0.endlessOffline.append(offlineOnly)
        }
        while answers.holdsEndless { try? await Task.sleep(for: .milliseconds(5)) }
        let found = state.withLock { $0.similar.isEmpty ? .success([]) : $0.similar.removeFirst() }
        return FfiEndlessResponse(tracks: try found.get().map { .fake($0) }, feel: req.feel ?? .balanced, usedSonic: false)
    }

    // MARK: Notifications

    func listNotifications(limit: UInt32?, offset: UInt32?, unreadOnly: Bool?) async throws -> FfiNotificationListPage {
        journal.add("inbox")
        let answers = answers
        while self.answers.holdsNotifications { try? await Task.sleep(for: .milliseconds(5)) }
        if let error = answers.notificationError { throw error }
        return FfiNotificationListPage(
            items: answers.notifications, unreadCount: UInt64(answers.notifications.count { $0.readAt == nil }), nextCursor: nil,
            newestId: answers.notifications.first?.id)
    }

    private func read(from first: Int, only ids: [String]? = nil) throws -> UInt64 {
        if let error = answers.notificationError { throw error }
        state.withLock { answers in
            for index in answers.notifications.indices where index >= first {
                if ids?.contains(answers.notifications[index].id) != false { answers.notifications[index].readAt = "now" }
            }
        }
        return 1
    }

    func markNotificationsRead(ids: [String], all: Bool) async throws -> UInt64 {
        journal.add("read \(ids.joined(separator: " "))")
        return try read(from: 0, only: ids)
    }

    func markAllNotificationsRead(upTo: String?) async throws -> UInt64 {
        journal.add("read all to \(upTo ?? "the end")")
        return try read(from: answers.notifications.firstIndex { $0.id == upTo } ?? 0)
    }

    func dismissNotifications(ids: [String], all: Bool) async throws -> UInt64 {
        journal.add("dismiss \(ids.joined(separator: " "))")
        if let error = answers.notificationError { throw error }
        state.withLock { $0.notifications.removeAll { ids.contains($0.id) } }
        return 1
    }

    func getShareBatch(batchId: String, recipientUserId: String?) async throws -> FfiShareBatchDetail {
        guard let share = answers.shares[batchId] else { throw FfiError.ServerHttp(status: 404, body: "") }
        return share
    }

    // MARK: Transfers

    func transferSnapshot() async throws -> FfiTransferSnapshot {
        let list = answers.transfers
        if answers.holdsTransfers { journal.add("transfers") }
        while answers.holdsTransfers { try? await Task.sleep(for: .milliseconds(5)) }
        return list
    }

    func stopDownloads(items: [String]) async throws {
        journal.add("stop \(items.joined(separator: " "))")
        let error = state.withLock { answers in
            answers.transfers = answers.transfersAfterStop ?? answers.transfers
            return answers.stopError
        }
        if let error { throw error }
    }

    func dismissTransfers(items: [String]) async throws -> UInt32 {
        journal.add("dismiss \(items.joined(separator: " "))")
        return UInt32(items.count)
    }

    func clearTransferHistory(items: [String]) async throws -> UInt32 {
        journal.add("clear \(items.joined(separator: " "))")
        return UInt32(items.count)
    }

    func libraryInsights() async throws -> FfiLibraryInsights { answers.insights }
    func libraryStats() async throws -> FfiLibraryStats {
        let answers = answers
        return FfiLibraryStats(
            artistCount: UInt64(answers.artists.count), albumCount: UInt64(answers.albums.count), trackCount: UInt64(answers.songs.count),
            playlistCount: UInt64(answers.playlists.count), starredTrackCount: 0, pendingDiscoveryCount: 0, readWhole: true, navidrome: nil)
    }

    func syncNow(forceFull: Bool) async throws -> FfiSyncReport {
        journal.add("sync")
        while answers.holdsSync { try await Task.sleep(for: .milliseconds(5)) }
        let answer = state.withLock { $0.syncs.isEmpty ? .success(()) : $0.syncs.removeFirst() }
        try answer.get()
        return FfiSyncReport(
            fullSync: false, artistsSynced: 0, albumsSynced: 0, tracksSynced: 0, playlistsSynced: 0,
            discoveryTracksSynced: 0, starredReconciled: 0, warnings: [])
    }

    func drainOutbox() async throws -> FfiDrainReport {
        journal.add("drain waiting")
        return FfiDrainReport(replayed: 0, failed: 0, remaining: 0, nextRetryAt: nil)
    }

    func setOfflineOnly(offlineOnly: Bool) { journal.add("offline only \(offlineOnly)") }
    func pendingOutbox() async throws -> [FfiOutboxRow] { answers.waiting.filter { !$0.deadLetter } }
    func deadLetterOutbox() async throws -> [FfiOutboxRow] { answers.waiting.filter(\.deadLetter) }

    func retryDeadLetters() async throws -> UInt64 {
        journal.add("retry")
        return 0
    }

    func discoveryMixSettings() async throws -> FfiDiscoveryMixSettings? {
        if let error = answers.mixReadError { throw error }
        return answers.mixSettings
    }

    func setDiscoveryMixSettings(expected: FfiDiscoveryMixSettings, updated: FfiDiscoveryMixSettings) async throws -> FfiDiscoveryMixSettings {
        state.withLock { $0.sentMixes.append((expected, updated)) }
        if let error = answers.mixError { throw error }
        try save { $0.mixSettings = updated }
        return updated
    }

    func refreshDiscoveryHistory() async throws -> FfiDiscoveryHistory? {
        journal.add("ask history")
        if let error = answers.historyReadError { throw error }
        return answers.history
    }

    func setDiscoveryHistory(expected: FfiDiscoveryHistory, enabled: Bool) async throws -> FfiDiscoveryHistory {
        journal.add("count discovery \(enabled)")
        if let error = answers.historyError { throw error }
        var new = expected
        new.enabled = enabled
        new.generation += 1
        state.withLock { [new] in $0.history = new }
        return new
    }

    func setTransferListener(listener: any TransferEventListener) { listening.withLock { $0 = listener } }

    func connectTransfersWs() async throws {
        journal.add("connect")
        if answers.connectFails { throw FfiError.WebSocket(detail: "") }
    }

    func disconnectTransfersWs() async throws { journal.add("disconnect") }

    // MARK: Other devices

    func setEventListener(listener: any CoreEventListener) { hearing.withLock { $0 = listener } }

    func connectWs(heartbeatIntervalSecs: UInt64) async throws {
        journal.add("link \(heartbeatIntervalSecs)")
        let error = state.withLock { $0.linkErrors.isEmpty ? nil : $0.linkErrors.removeFirst() }
        if let error { throw error }
    }

    func disconnectWs() async throws { journal.add("unlink") }

    func connectUpdateStateForMember(snapshot: FfiPlaybackSnapshot, volume: Bool?) async throws {
        journal.add("report \(snapshot.songId ?? "-") \(snapshot.isPlaying)")
        state.withLock {
            $0.reports.append(snapshot)
            $0.memberVolume = volume
        }
    }

    func connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) async throws {
        if answers.cannotSend { throw FfiError.WebSocket(detail: "") }
        journal.add("to \(targetDeviceId) \(command)")
        state.withLock { $0.commands.append(command) }
    }

    func connectClaimActive() async throws {
        if answers.cannotSend { throw FfiError.WebSocket(detail: "") }
        journal.add("claim")
    }

    func connectRenameDevice(name: String) async throws { journal.add("name \(name)") }

    func connectTransferPlaybackTo(targetDeviceId: String, snapshot: FfiPlaybackSnapshot, moveId: String?) async throws {
        if answers.cannotSend { throw FfiError.WebSocket(detail: "") }
        journal.add("move \(snapshot.songId ?? "-") to \(targetDeviceId)")
        state.withLock { $0.moved.append((targetDeviceId, snapshot, moveId)) }
    }

    func syncSongById(songId: String) async throws -> FfiTrack? {
        journal.add("look up \(songId)")
        while answers.holdsLookups { try await Task.sleep(for: .milliseconds(5)) }
        return answers.songsOnServer.first { $0.id == songId }
    }

    func shutdown() async throws { journal.add("shutdown") }

    // MARK: Library

    func listAlbums(artistId: String?) async throws -> [FfiAlbum] {
        answers.albums.filter { artistId == nil || $0.artistId == artistId }
    }
    func listArtists() async throws -> [FfiArtist] { answers.artists }
    func listPlaylists() async throws -> [FfiPlaylist] { answers.playlists }
    func listStarredTracks() async throws -> [FfiTrack] {
        let answers = answers
        guard let members = answers.members[.starred] else { return answers.songs.filter(\.starred) }
        return answers.songs.filter { members.contains($0.id) }
    }
    func getAlbum(albumId: String) async throws -> FfiAlbum? { answers.albums.first { $0.id == albumId } }
    func getArtist(artistId: String) async throws -> FfiArtist? { answers.artists.first { $0.id == artistId } }
    func listTracksByAlbum(albumId: String) async throws -> [FfiTrack] {
        let answers = answers
        if let members = answers.members[.album(id: albumId)] { return answers.songs.filter { members.contains($0.id) } }
        return answers.songs.filter { $0.albumId == albumId }
    }
    func listTracksByPlaylist(playlistId: String) async throws -> [FfiTrack] {
        let answers = answers
        guard let members = answers.members[.playlist(id: playlistId)] else { return answers.songs }
        return members.compactMap { id in answers.songs.first { $0.id == id } }
    }

    /// Like the core: each song once.
    func getTracksByIds(ids: [String]) async throws -> [FfiTrack] {
        let songs = answers.songs
        return Set(ids).compactMap { id in songs.first { $0.id == id } }
    }

    func listTracks(
        query: String?, sort: FfiTrackSort, ascending: Bool, offlineOnly: Bool, starredOnly: Bool, limit: UInt32,
        offset: UInt32
    ) async throws -> FfiTrackPage {
        journal.add("songs \(sort) \(ascending ? "up" : "down") \(offset)+\(limit)")
        let songs = answers.listsSongs ? answers.songs : []
        return FfiTrackPage(tracks: Array(songs.dropFirst(Int(offset)).prefix(Int(limit))), totalCount: numericCast(songs.count))
    }

    func searchLocal(query: String, limit: UInt32) async throws -> FfiSearchResults {
        journal.add("search \(query)")
        var found = FfiSearchResults.empty(query)
        if answers.listsSongs { found.localTracks = answers.songs.filter { $0.title.localizedCaseInsensitiveContains(query) } }
        return found
    }

    func resolvePlaybackSourceWithOffline(
        trackId: String, profile: FfiAudioQualityProfile, offlineOnly: Bool
    ) async throws -> FfiPlaybackSource {
        if answers.files.contains(trackId) {
            journal.add("file \(trackId)\(offlineOnly ? " offline" : "")")
            return .localFile(
                path: "content://soulbeet-ios/\(Self.fileName(trackId))", format: "mp3", bitRate: 320)
        }
        if offlineOnly { throw FfiError.Offline(detail: "") }
        return try await source(trackId, profile)
    }

    /// For songs with a short name.
    static func fileName(_ id: String) -> String {
        let hex = id.utf8.map { String($0, radix: 16) }.joined()
        return "00000000-0000-0000-0000-\(String(repeating: "0", count: 12 - hex.count))\(hex).mp3"
    }

    func resolveStreamSource(trackId: String, profile: FfiAudioQualityProfile) async throws -> FfiPlaybackSource {
        try await source(trackId, profile)
    }

    private func source(_ id: String, _ profile: FfiAudioQualityProfile) async throws -> FfiPlaybackSource {
        let error = state.withLock { $0.sourceErrors.isEmpty ? nil : $0.sourceErrors.removeFirst() }
        if let delay = answers.delays[id] {
            // Like the core, this does not notice that nobody waits any more.
            await Task.detached { try? await Task.sleep(for: .milliseconds(delay)) }.value
        }
        if let error { throw error }
        let song = answers.songs.first { $0.id == id }
        var (format, rate) = (song?.suffix ?? "raw", song?.bitRate.map { UInt32($0) })
        if case .customTranscode(let type, let most) = profile { (format, rate) = (type, most) }
        if let streams = answers.streams {
            return .streamUrl(
                url: "\(streams)/rest/stream?u=alice&t=key&id=\(id)&format=\(format)", format: format, bitRate: rate, headers: [])
        }
        return .streamUrl(
            url: "https://example.com/\(id)/\(Self.name(profile))?u=alice&t=\(answers.hasNoKey ? "" : "key")", format: format, bitRate: rate,
            headers: [])
    }

    func savePlaybackSession(session: FfiPersistedPlaybackSession) async throws {
        journal.add("save \(session.queueTrackIds.joined()) \(session.currentIndex) \(session.positionMs)")
        state.withLock { $0.saved = session }
    }

    func recordListen(listen: FfiListen) async throws {
        let place = listen.playlistId.map { "playlist:\($0)" } ?? "album"
        journal.add("heard \(listen.songId) \(place) #\(listen.index) \(listen.positionMs)")
    }

    func resumeTiles() async throws -> [FfiResumeTile] { answers.tiles }
    func syncResumePoints() async throws { journal.add("send places") }

    func loadPlaybackSession() async throws -> FfiPersistedPlaybackSession? { answers.saved }
    func classifyDiscovery(trackId: String) async throws -> Bool? { answers.isDiscovery }
    func discoveryHistorySync() -> FfiDiscoveryHistory? { answers.history }

    func enqueueMutation(mutation: FfiOutboxMutation) async throws -> Int64 {
        let error = state.withLock { $0.editErrors.isEmpty ? nil : $0.editErrors.removeFirst() }
        if let error { throw error }
        // Like the core, the library on the phone changes at once.
        func change(_ id: String, _ edit: (inout FfiTrack) -> Void) {
            state.withLock { answers in
                for index in answers.songs.indices where answers.songs[index].id == id { edit(&answers.songs[index]) }
            }
        }
        switch mutation {
        case .scrobble(let id, let submission, _): journal.add("play \(id) \(submission)")
        case .star(let id, let pick):
            journal.add("star \(id) \(pick ?? "nil")")
            change(id) {
                $0.starred = true
                $0.isDiscovery = false
            }
        case .unstar(let id, let pick):
            journal.add("unstar \(id) \(pick ?? "nil")")
            change(id) { $0.starred = false }
        case .rate(let id, let rating, let pick):
            journal.add("rate \(id) \(rating) \(pick ?? "nil")")
            change(id) { $0.userRating = Int64(rating) }
        case .keep(let id, let pick, _):
            journal.add("keep \(id) \(pick ?? "nil")")
            change(id) { $0.isDiscovery = false }
        case .drop(let id, let pick, let confirms):
            journal.add("drop \(id) \(pick ?? "nil") \(confirms)")
            state.withLock { $0.songs.removeAll { $0.id == id } }
        }
        return 1
    }

    func listDiscoveryTriage(pendingOnly: Bool) async throws -> [FfiDiscoveryTrack] {
        answers.triage.filter { !pendingOnly || $0.status == "pending" }
    }

    // MARK: What the account allows

    private func answerPreferences(_ line: String) async throws -> FfiLibraryPreferences {
        journal.add(line)
        while answers.holdsPreferences { try? await Task.sleep(for: .milliseconds(5)) }
        if let error = answers.preferenceError { throw error }
        guard let preferences = answers.preferences else { throw FfiError.Http(detail: "") }
        return preferences
    }

    private func save(_ change: (inout Answers) -> Void) throws {
        try state.withLock { answers in
            if answers.saveError == nil || answers.savesAnyway { change(&answers) }
            if let error = answers.saveError { throw error }
        }
    }

    func getLibraryPreferences() async throws -> FfiLibraryPreferences { try await answerPreferences("ask preferences") }

    func setAcceptShares(acceptShares: Bool) async throws -> Bool {
        _ = try await answerPreferences("accept shares \(acceptShares)")
        try save { $0.preferences?.acceptShares = acceptShares }
        return acceptShares
    }

    func setLrclibWordTiming(enabled: Bool) async throws -> Bool {
        _ = try await answerPreferences("word timing \(enabled)")
        try save { $0.preferences?.lrclibWordTiming = enabled }
        return enabled
    }

    func oneStarDeletion() -> Bool? { answers.oneStar }

    func oneStarDeletionRead() -> Bool? { answers.oneStarRead }

    func setWeatherCoordinates(lat: Double?, lon: Double?) {
        journal.add("weather " + (lat.flatMap { lat in lon.map { "\(lat) \($0)" } } ?? "none"))
    }

    func setOneStarDeletion(on: Bool) async throws {
        journal.add("one star deletes \(on)")
        while answers.holdsPreferences { try? await Task.sleep(for: .milliseconds(5)) }
        try state.withLock { answers in
            guard let refusal = answers.oneStarRefusal else { return answers.oneStarRead = on }
            answers.oneStarRead = refusal.read
            throw refusal.error
        }
    }

    func refreshOneStarDeletion() async throws -> Bool? {
        journal.add("ask one star")
        if answers.oneStarHangs { try? await Task.detached { try await Task.sleep(for: .seconds(3)) }.value }
        state.withLock { $0.oneStar = $0.oneStarOnServer }
        return answers.oneStar
    }

    func takeRefusedHearts() async throws -> [RefusedHeart] {
        state.withLock { answers in
            defer { answers.refusedHearts = [] }
            return answers.refusedHearts
        }
    }

    func takeRefusedRatings() async throws -> [RefusedRating] {
        state.withLock { answers in
            defer { answers.refusedRatings = [] }
            return answers.refusedRatings
        }
    }

    func takeRefusedDecisions() async throws -> [FfiRefusedDecision] {
        state.withLock { answers in
            defer { answers.refusedDecisions = [] }
            return answers.refusedDecisions
        }
    }

    func enqueueDiscoveryPlay(play: FfiDiscoveryPlay) async throws -> Bool {
        journal.add("discovery play \(play.songId)")
        return true
    }

    func drainDiscoveryPlays() async throws -> Int64? {
        journal.add("drain discovery")
        return nil
    }

    private let fetching = Mutex((now: 0, most: 0))
    var mostCoversAtOnce: Int { fetching.withLock { $0.most } }

    func getOrFetchCoverArt(coverArtId: String, size: UInt32?) async throws -> String {
        journal.add("cover \(coverArtId) \(size ?? 0)")
        fetching.withLock {
            $0.now += 1
            $0.most = max($0.most, $0.now)
        }
        defer { fetching.withLock { $0.now -= 1 } }
        while answers.holdsCovers { try await Task.sleep(for: .milliseconds(5)) }
        guard let file = answers.covers[coverArtId] else { throw FfiError.InvalidInput(detail: "") }
        return file
    }
}

/// Not marked with `Sendable` checks: tests use it on the main thread only.
final class FakePick: SourcePickHandleProtocol, @unchecked Sendable {
    let target: FfiPickTarget
    let found: FfiPickFound?
    let listener: any SourcePickListener
    let journal = Journal()
    var shown = FfiPickView.fake()
    var isLocked = false

    init(target: FfiPickTarget, found: FfiPickFound?, listener: any SourcePickListener) {
        self.target = target
        self.found = found
        self.listener = listener
    }

    func askAgain(service: String) { journal.add("ask \(service)") }
    func cameIntoSight() { journal.add("seen") }
    func chooseOtherSource() { journal.add("other") }
    func download() { journal.add("download") }
    func leaveOtherSource() -> String? { journal.add("leave other"); return nil }
    func openedAgain(found: FfiPickFound?) { journal.add("again \(found?.searchId ?? "nil")") }
    func putAway() { journal.add("away") }
    func retry() { journal.add("retry") }
    func searchAgain() { journal.add("search again") }
    func setService(service: String?) { journal.add("service \(service ?? "all")") }
    func setSort(sort: FfiPickSort) { journal.add("sort \(sort)") }
    func takesPress(action: FfiPickAction, heldMs: UInt64) -> Bool { journal.add("press \(action)"); return !isLocked }
    func toggleAll(card: String) { journal.add("all \(card)") }
    func toggleCard(card: String) { journal.add("card \(card)") }
    func toggleSong(song: String) { journal.add("song \(song)") }
    func view() -> FfiPickView { shown }
}

extension FfiPickView {
    static func fake(
        cards: [FfiPickCard] = [], searching: Bool = false, hasOpenSongs: Bool = true,
        bar: FfiPickBar = .choose(songs: 0, services: [], nameServices: false, folderMissing: false)
    ) -> FfiPickView {
        FfiPickView(
            otherSource: nil, searching: searching, nothingFound: false, noAnswer: nil, leftOut: nil,
            sources: UInt32(cards.count), unavailable: [], asked: ["Soulseek"], sort: .bestMatch, service: nil,
            services: [FfiPickService(id: "slskd", name: "Soulseek", sources: UInt32(cards.count))], activeFilters: 0,
            cards: cards, earlier: [], sending: false, hasOpenSongs: hasOpenSongs, bar: bar)
    }
}

extension FfiPickResult {
    static func fake(
        _ heading: FfiPickHeading, queued: UInt32 = 0, songs: UInt32 = 1, reasons: [FfiPickReason] = [], retry: UInt32 = 0,
        wait: UInt32? = nil, otherSource: UInt32 = 0, transfers: Bool = false
    ) -> FfiPickResult {
        FfiPickResult(
            heading: heading, queued: queued, songs: songs, reasons: reasons, retry: retry, wait: wait, otherSource: otherSource,
            transfers: transfers)
    }
}

extension FfiPickCard {
    static func fake(
        _ title: String, service: String = "Soulseek", best: Bool = false, startsLossy: Bool = false, quality: String = "FLAC 24/96",
        expected: UInt32? = nil, freeSlot: Bool? = true, queue: UInt64? = nil, open: Bool = false, all: FfiPickAll = .none,
        songs: [FfiPickSong] = [.fake("One"), .fake("Two")]
    ) -> FfiPickCard {
        FfiPickCard(
            key: title, title: title, artist: "Artist", service: service, credit: nil, best: best, startsLossy: startsLossy,
            quality: quality, tracks: UInt32(songs.count), expected: expected, bytes: 2_000_000_000, speed: 6_100_000,
            owner: "listener", freeSlot: freeSlot, queue: queue, page: nil, open: open, all: all, songs: songs)
    }
}

extension FfiPickSong {
    static func fake(_ title: String, _ state: FfiPickSongState = .open) -> FfiPickSong {
        FfiPickSong(key: title, title: title, file: nil, seconds: 200, bytes: 30_000_000, state: state)
    }
}

extension FakeCore {
    func findClips(ask: FfiClipAsk) async throws -> FfiClipAnswer {
        journal.add("clips \(ask.keys.joined(separator: " "))")
        guard let clips = answers.clips else { throw FfiError.Offline(detail: "") }
        return try await clips.findClips(ask: ask)
    }

    func searchRemote(
        query: String, provider: String?, limit: UInt32, more: any CatalogSearchListener
    ) async throws -> FfiRemoteCatalogResults {
        let words = [query, provider].compactMap(\.self).joined(separator: " ")
        state.withLock { $0.catalogListeners[words] = more }
        journal.add("catalog \(words)")
        for part in answers.catalogParts[words] ?? [] { more.onPart(found: part) }
        if let delay = answers.catalogDelays[words] {
            // Like the core, this does not notice that nobody waits any more.
            await Task.detached { try? await Task.sleep(for: .milliseconds(delay)) }.value
        }
        if let error = answers.catalogErrors[words] { throw error }
        guard let found = answers.catalog[words] else { throw FfiError.ServerHttp(status: 500, body: "") }
        return found
    }

    func catalogCover(releaseMbid: String, releaseGroupMbid: String?) async throws -> Data? {
        journal.add("online cover \(releaseMbid) \(releaseGroupMbid ?? "nil")")
        // Like the core, this does not notice that nobody waits any more.
        while answers.holdsCatalogCovers { try? await Task.detached { try await Task.sleep(for: .milliseconds(5)) }.value }
        return try answers.catalogCovers[releaseMbid]?.get()
    }

    func getRemoteAlbum(albumId: String, title: String) async throws -> FfiRemoteAlbumDetail {
        journal.add("online album \(albumId) \(title)")
        guard let album = answers.remoteAlbums[albumId] else { throw FfiError.ServerHttp(status: 500, body: "") }
        return album
    }

    func getRemoteArtist(
        artistId: String, name: String?, more: any CatalogArtistListener
    ) async throws -> FfiRemoteArtistDetail {
        journal.add("online artist \(artistId) \(name ?? "nil")")
        if let part = answers.artistParts[artistId] { more.onPart(found: part) }
        while answers.holdsArtists { try? await Task.sleep(for: .milliseconds(5)) }
        guard let artist = answers.remoteArtists[artistId] else { throw FfiError.ServerHttp(status: 500, body: "") }
        return artist
    }

    func downloadRemoteAlbum(album: FfiOnlineAlbumMatch) async throws -> String {
        journal.add("get album \(album.id)")
        while answers.holdsAlbums { try? await Task.sleep(for: .milliseconds(5)) }
        let error = state.withLock { $0.albumErrors.isEmpty ? nil : $0.albumErrors.removeFirst() }
        if let error { throw error }
        return "batch \(album.id)"
    }

    func followRequest(requestId: String, jobId: String, artist: String, title: String) async throws {
        journal.add("follow \(requestId) \(jobId)")
    }

    func listedSongs(songs: [FfiOnlineTrackMatch]) async throws -> [FfiTransferState?] {
        songs.map { answers.listed[$0.title] }
    }

    func directSearchServices() async throws -> [FfiDirectService] {
        journal.add("services")
        return try answers.directServices.get()
    }

    func sourcePick(
        for target: FfiPickTarget, found: FfiPickFound?, listener: any SourcePickListener
    ) -> any SourcePickHandleProtocol {
        let pick = FakePick(target: target, found: found, listener: listener)
        state.withLock { $0.picks.append(pick) }
        return pick
    }

    func waitingSources(jobId: String) async throws -> FfiPickFound? {
        journal.add("sources \(jobId)")
        return answers.waitingSources[jobId]
    }

    func dismissWaiting(jobId: String) async throws { journal.add("dismiss waiting \(jobId)") }

    func jobDiagnosis(jobId: String) async throws -> FfiDiagnosis {
        journal.add("diagnosis \(jobId)")
        guard let known = answers.diagnoses[jobId] else { throw FfiError.ServerHttp(status: 500, body: "") }
        return known
    }

    func fetchImportChoices(item: String) async throws -> FfiMatchChoices {
        journal.add("matches \(item)")
        while answers.holdsMatches { try? await Task.sleep(for: .milliseconds(5)) }
        guard let found = answers.matches[item] else { throw FfiError.ServerHttp(status: 500, body: "") }
        return found
    }

    func resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) async throws {
        journal.add("import \(item) \(choice) \(job ?? "nil")")
        while answers.holdsMatches { try? await Task.sleep(for: .milliseconds(5)) }
        let error = state.withLock { $0.matchErrors.isEmpty ? nil : $0.matchErrors.removeFirst() }
        if let error { throw error }
    }
}

extension FfiTrack {
    static func fake(
        _ id: String, album: String? = nil, seconds: Int64 = 200, suffix: String? = "mp3", bitRate: Int64? = 192,
        isLossless: Bool = false, isDiscovery: Bool = false
    ) -> FfiTrack {
        FfiTrack(
            id: id, title: "Song \(id)", artistId: nil, artistName: "Artist", albumId: album, albumName: "Album",
            trackNumber: nil, discNumber: nil, durationSecs: seconds, year: nil, genre: nil, bitRate: bitRate,
            suffix: suffix, contentType: nil, sizeBytes: nil, coverArtId: nil, path: nil, starred: false,
            userRating: 0, playCount: 0, lastPlayedAt: nil, musicbrainzId: nil, isDiscovery: isDiscovery,
            rgTrackGain: nil, rgAlbumGain: nil, rgTrackPeak: nil, rgAlbumPeak: nil, updatedAt: 0,
            isLossless: isLossless)
    }
}

extension FfiArtist {
    static func fake(_ id: String, name: String) -> FfiArtist {
        FfiArtist(id: id, name: name, albumCount: 1, coverArtId: nil, starred: false, musicbrainzId: nil, updatedAt: 0)
    }
}

extension FfiAlbum {
    static func fake(_ id: String, artist: String? = nil, cover: String? = nil, created: String? = nil) -> FfiAlbum {
        FfiAlbum(
            id: id, name: "Album \(id)", artistId: artist, artistName: "Artist", year: nil, genre: nil, songCount: 1,
            durationSecs: 200, coverArtId: cover, starred: false, createdAt: created, updatedAt: 0, libraryKey: nil)
    }
}

final class FakeCores: CoreOpening {
    let core: FakeCore
    private let failure = Mutex<FfiError?>(nil)
    private let deletionFails = Mutex(false)
    var openError: FfiError? {
        get { failure.withLock { $0 } }
        set { failure.withLock { $0 = newValue } }
    }
    var cannotDelete: Bool {
        get { deletionFails.withLock { $0 } }
        set { deletionFails.withLock { $0 = newValue } }
    }

    init(_ core: FakeCore) { self.core = core }

    func open(_ session: SavedSession) async throws -> any SessionCore {
        core.journal.add("open \(session.account.username) \(session.token)")
        if let openError { throw openError }
        return core
    }

    func deleteEverything() throws {
        if cannotDelete { throw CocoaError(.fileWriteNoPermission) }
        core.journal.add("delete")
    }
}

extension FfiNavidromeCredentials {
    static let fake = FfiNavidromeCredentials(
        baseUrl: "https://example.com", username: "alice", subsonicSalt: "", subsonicToken: "", apiVersion: "1.16.1",
        clientName: "Soulbeet")
}

extension FfiClientBootstrap {
    static func with(navidrome: FfiNavidromeCredentials?, covers: Bool = false, clips: Bool = false) -> FfiClientBootstrap {
        FfiClientBootstrap(
            userId: "u1", username: "alice", isAdmin: false, navidrome: navidrome, promoteThreshold: 4,
            autoDeleteEnabled: nil, discoveryEnabled: true, locale: nil, scrobbleDiscoveryPreviews: nil,
            scrobbleDiscoveryGeneration: nil, catalogCovers: covers, clips: clips)
    }
}

extension FfiOutboxRow {
    static func fake(_ seq: Int64, failed: Bool = false) -> FfiOutboxRow {
        FfiOutboxRow(
            seq: seq, idempotencyKey: "", kind: "keep", songId: "s\(seq)", payloadJson: "{}", createdAt: 0, attempts: 1, lastError: nil,
            nextRetryAt: 0, deadLetter: failed)
    }
}

extension FfiPinTarget {
    var name: String {
        switch self {
        case .track(let id): "song:\(id)"
        case .album(let id): "album:\(id)"
        case .playlist(let id): "playlist:\(id)"
        default: "\(self)"
        }
    }
}

extension FfiDiscoveryTrack {
    static func fake(_ id: String, song: String?, status: String = "pending", expires: String? = nil) -> FfiDiscoveryTrack {
        FfiDiscoveryTrack(
            id: id, songId: song, artist: "Artist", title: "Song", album: nil, folderPath: nil, profileSlug: nil,
            mixSlug: nil, status: status, createdAt: nil, expiresAt: expires, reasonJson: nil,
            excludeFromCoreTaste: false, updatedAt: 0)
    }
}

extension FfiPlaylist {
    static func mix(_ slug: String, kind: String = "moment", songs: Int64 = 25, cover: String? = nil) -> FfiPlaylist {
        var mix = own(slug, songs: songs, cover: cover)
        mix.kind = kind
        mix.slug = slug
        return mix
    }

    static func own(_ name: String, songs: Int64 = 25, cover: String? = nil) -> FfiPlaylist {
        FfiPlaylist(
            id: name, name: name, comment: nil, owner: nil, songCount: songs, durationSecs: songs * 200, coverArtId: cover,
            isSmart: false, kind: "user", slug: nil, changedAt: nil, offlinePriority: false, updatedAt: 0)
    }
}

extension FfiTransferDetails {
    static let empty = FfiTransferDetails(
            results: [], lastCheck: nil, service: nil, sources: [], sizeBytes: 0, speedBps: 0, file: nil, keptIn: nil,
            output: nil, jobId: nil)
}

extension FfiTransferItem {
    static func fake(_ item: String, _ state: FfiTransferState = .downloading, canCancel: Bool = true) -> FfiTransferItem {
        FfiTransferItem(
            id: item, item: item, source: "source", backend: nil, batchId: nil, batchLabel: nil, title: "Song \(item)",
            artist: "Artist", state: state, progress: 40, speedBps: 0, sizeBytes: 0, transferredBytes: 0, error: nil,
            skipReason: nil, candidateCount: nil, canCancel: canCancel, needsAttention: false, isActive: canCancel,
            problem: nil, menu: [], importSent: false, isChecking: false, details: .empty)
    }
}

extension FfiTransferGroup {
    static func fake(
        _ id: String, _ section: FfiTransferSection = .inProgress, title: String = "Morning Tide", isAlbum: Bool = false,
        notes: [FfiTransferNote] = [], ending: FfiTransferState? = nil, percent: UInt8 = 0, items: [FfiTransferItem] = [],
        removable: [String] = []
    ) -> FfiTransferGroup {
        FfiTransferGroup(
            groupId: id, batchId: nil, isAlbum: isAlbum, title: title, artist: "Static Harbor", section: section, notes: notes,
            ending: ending, check: nil, percent: percent, items: items, activeCount: 0, needsAttentionCount: 0,
            completedCount: 0, keptItem: nil, importSent: false, lossyService: nil, main: nil, menu: [], held: [],
            opensDetails: false,
            details: .empty,
            removable: removable, waiting: nil)
    }
}

extension FfiTransferGroup {
    static func waiting(_ id: String, title: String) -> FfiTransferGroup {
        var group = fake(id, .needsSource, title: title)
        group.waiting = FfiWaiting(
            jobId: id, target: .song(
                title: title, artist: "Static Harbor", album: nil, recordingMbid: nil, seconds: nil, key: nil, disc: nil, position: nil),
            nameKey: nil)
        group.main = .pickSource
        group.menu = [.tryAgain, .removeFromList]
        return group
    }

    static func kept(_ id: String, title: String) -> FfiTransferGroup {
        var group = fake(id, .needsMatch, title: title, isAlbum: true)
        group.keptItem = id
        group.main = .chooseMatch
        group.menu = [.matchAgain, .currentTags]
        return group
    }
}

extension FfiTransferSnapshot {
    /// Something in every section.
    static let many = fake(
        [
            .waiting("1", title: "Lanterns"), .kept("2", title: "Paper Harbor"),
            .fake("3", .needsAttention, title: "Echo", notes: [.needAttention(songs: 1)]),
            .fake("4", .failed, title: "Kestrel", notes: [.problem(problem: .badFile)], removable: ["4"]),
            .fake(
                "5", title: "A Very Long Album Title That Does Not Fit on One Line at All", isAlbum: true,
                notes: [.downloading(percent: 42), .failedSongs(songs: 1)], percent: 42,
                items: [.fake("5a"), .fake("5b"), .fake("5c", .failed, canCancel: false)]),
            .fake("6", title: "Under Glass", notes: [.queued(atSource: true, position: 3)], items: [.fake("6a", .queued)]),
            .fake("7", .completed, title: "Night Owls", ending: .inLibrary),
        ], history: ["7"], active: 3, attention: 12)

    static func fake(
        _ groups: [FfiTransferGroup] = [], history: [String] = [], active: UInt32 = 0, attention: UInt32 = 0,
        freshness: FfiFreshness = .live
    ) -> FfiTransferSnapshot {
        FfiTransferSnapshot(
            connected: true, freshness: freshness, items: groups.flatMap(\.items), groups: groups, history: history,
            activeCount: active, needsAttentionCount: attention, lists: 1, onItsWay: nil, holdsRequests: false)
    }
}

extension FfiDiscoveryMixSettings {
    static func fake(isOn: Bool = true) -> FfiDiscoveryMixSettings {
        FfiDiscoveryMixSettings(
            enabled: isOn, skipLive: true, seasonal: true,
            mixes: [
                FfiDiscoveryMix(profile: "conservative", enabled: true, name: "Comfort Zone", trackCount: 10, days: 21),
                FfiDiscoveryMix(profile: "balanced", enabled: true, name: "Fresh Mix", trackCount: 10, days: 14),
                FfiDiscoveryMix(profile: "adventurous", enabled: false, name: "Far Out", trackCount: 5, days: 7),
            ], userId: "u1", sessionId: "x", playlistRepairNeeded: false)
    }
}

extension FfiUserNotification {
    static func share(
        _ id: String, from sender: String = "bob", isAlbum: Bool = false, songs: UInt32 = 1, isRead: Bool = false,
        at time: String = "2026-12-20T10:00:00Z", cover: String? = nil
    ) -> FfiUserNotification {
        FfiUserNotification(
            id: id, kind: "share", title: "", body: "",
            sharePayload: FfiShareNotificationPayload(
                batchId: "batch-\(id)", senderUserId: "u2", senderUsername: sender, isAlbum: isAlbum, trackCount: songs,
                alreadyOwnedCount: 0, leadTitle: "Paper Lanterns", leadArtist: "Static Harbor", leadAlbum: "Paper Harbor",
                leadSongId: "s1", coverArtId: cover),
            createdAt: time, readAt: isRead ? time : nil)
    }
}

extension FfiShareBatchTrack {
    static func fake(_ id: String, title: String, status: FfiShareBatchTrackStatus = .ready) -> FfiShareBatchTrack {
        FfiShareBatchTrack(
            shareId: id, title: title, artist: "Static Harbor", album: "Paper Harbor", durationS: 200, songId: id,
            albumId: "album2", coverArtId: "cover2", status: status)
    }
}

extension FfiShareBatchDetail {
    static func fake(_ tracks: [FfiShareBatchTrack], isAlbum: Bool = false) -> FfiShareBatchDetail {
        FfiShareBatchDetail(
            batchId: "batch", senderUsername: "bob", recipientUsernames: ["alice"], isRecipient: true,
            createdAt: "2026-12-20T10:00:00Z", isAlbum: isAlbum, albumName: isAlbum ? "Paper Harbor" : nil,
            albumId: isAlbum ? "album2" : nil, coverArtId: "cover2", alreadyOwnedCount: 0, indexingCount: 0, tracks: tracks)
    }
}

extension FfiMatchChoices {
    static func fake(
        _ kind: FfiMatchKind = .album, job: String? = "job1", titles: [String] = ["First", "Second"], missingTags: Bool = false
    ) -> FfiMatchChoices {
        FfiMatchChoices(
            kind: kind, candidates: titles.map { .fake($0) }, missingTags: missingTags, canSeparate: false,
            tags: FfiImportTags(artist: "", title: "", album: nil, year: nil), job: job)
    }
}

extension FfiMatchCandidate {
    static func fake(_ title: String) -> FfiMatchCandidate {
        FfiMatchCandidate(
            dataSource: "MusicBrainz", id: title, artist: "Artist", title: title, album: nil, year: nil, country: nil, disambig: nil,
            difference: nil, lengthSecs: nil, tracks: nil)
    }
}

/// Waits up to four seconds.
@MainActor
func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
    for _ in 0..<400 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
    #expect(condition(), sourceLocation: line)
}

extension FfiEndlessTrack {
    static func fake(_ id: String) -> FfiEndlessTrack {
        FfiEndlessTrack(
            songId: id, title: "Song \(id)", artist: "Artist", album: nil, albumId: nil, coverArtId: nil, duration: 200, rating: 0,
            starred: false, isDiscovery: false, reasonLabel: "Similar to \(id)", rgTrackGain: nil, rgAlbumGain: nil,
            rgTrackPeak: nil, rgAlbumPeak: nil, score: 1)
    }
}
