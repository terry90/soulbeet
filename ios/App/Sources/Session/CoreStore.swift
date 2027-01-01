import Foundation
import SoulbeetCore

/// The core's calls that a session needs. Tests put their own core behind it.
protocol SessionCore: AnyObject, Sendable {
    func setSoulbeetAuth(auth: FfiSoulbeetAuth) async throws
    /// Takes over the new session that the server answers with, and returns it.
    func changePassword(currentPassword: String, newPassword: String) async throws -> String?
    func fetchBootstrap() async throws -> FfiClientBootstrap?
    func setNavidromeCredentials(creds: FfiNavidromeCredentials) async throws
    func drainOutboxLast() async throws
    func outboxSummary() async throws -> FfiOutboxSummary
    func listOfflineTracks() async throws -> [FfiDownloadOutcome]
    func libraryStats() async throws -> FfiLibraryStats
    func libraryInsights() async throws -> FfiLibraryInsights
    func syncNow(forceFull: Bool) async throws -> FfiSyncReport
    func drainOutbox() async throws -> FfiDrainReport
    func setOfflineOnly(offlineOnly: Bool)
    /// How far an album or playlist was heard.
    func recordListen(listen: FfiListen) async throws
    func resumeTiles() async throws -> [FfiResumeTile]
    /// Exchanges the places with the server.
    func syncResumePoints() async throws
    func pendingOutbox() async throws -> [FfiOutboxRow]
    /// Changes the core gave up on.
    func deadLetterOutbox() async throws -> [FfiOutboxRow]
    /// Leaves out a Drop that would delete files.
    func retryDeadLetters() async throws -> UInt64
    func setTransferListener(listener: any TransferEventListener)
    func connectTransfersWs() async throws
    func disconnectTransfersWs() async throws
    func setEventListener(listener: any CoreEventListener)
    func connectWs(heartbeatIntervalSecs: UInt64) async throws
    func disconnectWs() async throws
    func connectUpdateStateForMember(snapshot: FfiPlaybackSnapshot, volume: Bool?) async throws
    var memberService: any MemberRemoteCore { get }
    func connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) async throws
    func connectClaimActive() async throws
    func connectRenameDevice(name: String) async throws
    func connectTransferPlaybackTo(targetDeviceId: String, snapshot: FfiPlaybackSnapshot, moveId: String?) async throws
    func syncSongById(songId: String) async throws -> FfiTrack?
    func shutdown() async throws

    func listAlbums(artistId: String?) async throws -> [FfiAlbum]
    func listArtists() async throws -> [FfiArtist]
    func listPlaylists() async throws -> [FfiPlaylist]
    func listStarredTracks() async throws -> [FfiTrack]
    func listTracks(
        query: String?, sort: FfiTrackSort, ascending: Bool, offlineOnly: Bool, starredOnly: Bool, limit: UInt32,
        offset: UInt32
    ) async throws -> FfiTrackPage
    func getAlbum(albumId: String) async throws -> FfiAlbum?
    func getArtist(artistId: String) async throws -> FfiArtist?
    func listTracksByAlbum(albumId: String) async throws -> [FfiTrack]
    func listTracksByPlaylist(playlistId: String) async throws -> [FfiTrack]
    func getTracksByIds(ids: [String]) async throws -> [FfiTrack]
    func searchLocal(query: String, limit: UInt32) async throws -> FfiSearchResults
    /// The file on this phone, or else the server's address. With `offlineOnly`, also a file of an older version.
    func resolvePlaybackSourceWithOffline(
        trackId: String, profile: FfiAudioQualityProfile, offlineOnly: Bool
    ) async throws -> FfiPlaybackSource
    /// From the server, also when the song is on this phone.
    func resolveStreamSource(trackId: String, profile: FfiAudioQualityProfile) async throws -> FfiPlaybackSource
    func savePlaybackSession(session: FfiPersistedPlaybackSession) async throws
    func loadPlaybackSession() async throws -> FfiPersistedPlaybackSession?
    /// Asks the server only when the phone does not know.
    func classifyDiscovery(trackId: String) async throws -> Bool?
    func discoveryHistorySync() -> FfiDiscoveryHistory?
    func refreshDiscoveryHistory() async throws -> FfiDiscoveryHistory?
    /// For the whole account, on every device.
    func setDiscoveryHistory(expected: FfiDiscoveryHistory, enabled: Bool) async throws -> FfiDiscoveryHistory
    /// Nil when the server cannot change them safely.
    func discoveryMixSettings() async throws -> FfiDiscoveryMixSettings?
    func setDiscoveryMixSettings(expected: FfiDiscoveryMixSettings, updated: FfiDiscoveryMixSettings) async throws -> FfiDiscoveryMixSettings
    func enqueueMutation(mutation: FfiOutboxMutation) async throws -> Int64
    /// Similar songs. From the library on this phone when the server does not answer in time.
    func endlessNextWithOffline(req: FfiEndlessRequest, offlineOnly: Bool) async throws -> FfiEndlessResponse
    /// Similar songs for a song or an artist. A song comes first itself.
    func startRadio(seedSongId: String?, seedArtist: String?, limit: UInt32) async throws -> [FfiEndlessTrack]
    /// For the whole account. `previous` is what the listener saw before the edit.
    func syncEndlessSettings(
        previous: FfiEndlessSettings, edit: FfiEndlessSettings?, replay: Bool, useLocal: Bool?
    ) async throws -> FfiEndlessState
    func enqueueDiscoveryPlay(play: FfiDiscoveryPlay) async throws -> Bool
    func drainDiscoveryPlays() async throws -> Int64?
    func getOrFetchCoverArt(coverArtId: String, size: UInt32?) async throws -> String

    func pin(target: FfiPinTarget) async throws -> [String]
    func unpin(target: FfiPinTarget) async throws -> UInt64
    func clearUnpinnedCache() async throws -> UInt64
    func listPinnedTargets() async throws -> [FfiPinState]
    func pendingManualPinTracks(target: FfiPinTarget) async throws -> FfiPendingPin
    func nextPinRetryAt() async throws -> Int64?
    /// Goes on when the task is cancelled.
    func downloadTrack(
        trackId: String, profile: FfiAudioQualityProfile, pinned: Bool, pinSource: String?
    ) async throws -> FfiDownloadOutcome
    func cacheStats() async throws -> FfiCacheStats
    func cachePolicy() async throws -> FfiCachePolicy
    func setCachePolicy(policy: FfiCachePolicy) async throws

    func listNotifications(limit: UInt32?, offset: UInt32?, unreadOnly: Bool?) async throws -> FfiNotificationListPage
    func markNotificationsRead(ids: [String], all: Bool) async throws -> UInt64
    /// Without a name, all of them.
    func markAllNotificationsRead(upTo: String?) async throws -> UInt64
    func dismissNotifications(ids: [String], all: Bool) async throws -> UInt64
    func getShareBatch(batchId: String, recipientUserId: String?) async throws -> FfiShareBatchDetail

    func transferSnapshot() async throws -> FfiTransferSnapshot
    func stopDownloads(items: [String]) async throws
    /// Off the list only. These two ask the server nothing.
    func dismissTransfers(items: [String]) async throws -> UInt32
    func clearTransferHistory(items: [String]) async throws -> UInt32

    /// Without a provider, the server chooses the catalog. Tells `more` each part before the complete answer, from any thread,
    /// and once more even when nobody waits for it.
    func searchRemote(
        query: String, provider: String?, limit: UInt32, more: any CatalogSearchListener
    ) async throws -> FfiRemoteCatalogResults
    /// Which songs have a preview, and where this iPhone streams it from. Only when `FfiClipRows` says so.
    func findClips(ask: FfiClipAsk) async throws -> FfiClipAnswer
    /// Nil when the release has no cover.
    func catalogCover(releaseMbid: String, releaseGroupMbid: String?) async throws -> Data?
    func getRemoteAlbum(albumId: String, title: String) async throws -> FfiRemoteAlbumDetail
    /// Tells `more` the page while more albums are looked up, from any thread.
    func getRemoteArtist(
        artistId: String, name: String?, more: any CatalogArtistListener
    ) async throws -> FfiRemoteArtistDetail
    /// Gives the batch it downloads as.
    func downloadRemoteAlbum(album: FfiOnlineAlbumMatch) async throws -> String
    /// Makes sure that the end of a song asked for here is told, also after a break in the connection.
    func followRequest(requestId: String, jobId: String, artist: String, title: String) async throws
    /// What the list of transfers says of each song.
    func listedSongs(songs: [FfiOnlineTrackMatch]) async throws -> [FfiTransferState?]
    func directSearchServices() async throws -> [FfiDirectService]
    /// The news come from any thread.
    func sourcePick(
        for target: FfiPickTarget, found: FfiPickFound?, listener: any SourcePickListener
    ) -> any SourcePickHandleProtocol
    func waitingSources(jobId: String) async throws -> FfiPickFound?
    func dismissWaiting(jobId: String) async throws
    func fetchImportChoices(item: String) async throws -> FfiMatchChoices
    /// What the server recorded about a download.
    func jobDiagnosis(jobId: String) async throws -> FfiDiagnosis
    func resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) async throws

    func listDiscoveryTriage(pendingOnly: Bool) async throws -> [FfiDiscoveryTrack]
    /// Also asks whether the account deletes songs rated one star.
    func getLibraryPreferences() async throws -> FfiLibraryPreferences
    func setAcceptShares(acceptShares: Bool) async throws -> Bool
    func setLrclibWordTiming(enabled: Bool) async throws -> Bool
    /// Whether the account deletes library songs rated one star. Nil when nobody could ask, which does not mean no.
    func oneStarDeletion() -> Bool?
    func refreshOneStarDeletion() async throws -> Bool?
    /// For the setting itself: the last answer, also while nobody would tell of a change.
    func oneStarDeletionRead() -> Bool?
    /// Nil for both forgets the place. The next sync asks for the mixes that suit the weather there.
    func setWeatherCoordinates(lat: Double?, lon: Double?)
    /// After an error, `oneStarDeletionRead` tells a refusal from a change nobody knows about.
    func setOneStarDeletion(on: Bool) async throws
    /// Each of these tells every refused change once.
    func takeRefusedHearts() async throws -> [RefusedHeart]
    func takeRefusedRatings() async throws -> [RefusedRating]
    func takeRefusedDecisions() async throws -> [FfiRefusedDecision]
}

extension SoulbeetCoreHandle: SessionCore, MemberRemoteCore {
    var memberService: any MemberRemoteCore { self }

    func sourcePick(
        for target: FfiPickTarget, found: FfiPickFound?, listener: any SourcePickListener
    ) -> any SourcePickHandleProtocol {
        openSourcePick(target: target, found: found, listener: listener)
    }
}

protocol CoreOpening: Sendable {
    /// Opens the library of this account. Needs no connection.
    func open(_ session: SavedSession) async throws -> any SessionCore
    /// Only while no core is open.
    func deleteEverything() throws
}

struct CoreStore: CoreOpening {
    var data = URL.applicationSupportDirectory.appending(path: "Soulbeet", directoryHint: .isDirectory)
    /// Relative, because the core remembers the path of every cover and iOS moves the app's folder with every update.
    var artwork = URL(filePath: "Artwork", directoryHint: .isDirectory, relativeTo: .cachesDirectory)
    /// Inside `data`. Relative for the same reason: the core remembers the path of every song, too.
    var songs = URL(
        filePath: "../Application Support/Soulbeet/Cache", directoryHint: .isDirectory, relativeTo: .cachesDirectory)

    /// Call once, before a library is opened: the paths of `artwork` and `songs` start here.
    static func enterCachesFolder() {
        FileManager.default.changeCurrentDirectoryPath(URL.cachesDirectory.path)
    }

    /// The name of the settings to use, or nil for the app's own.
    var settings: String?

    /// Lyrics the user picked. In `data`, so that signing out deletes them, too.
    var lyrics: URL { data.appending(path: "lyrics.json", directoryHint: .notDirectory) }

    /// Downloads of the server that are over. Deleted with the rest, too.
    var transfers: URL { data.appending(path: "transfers.json", directoryHint: .notDirectory) }

    var storage: DownloadStorage {
        DownloadStorage(folder: data.appending(path: "Audio", directoryHint: .isDirectory), songs: songs)
    }

    func open(_ session: SavedSession) async throws -> any SessionCore {
        try prepareFolder()
        let defaults = settings.flatMap(UserDefaults.init(suiteName:)) ?? .standard
        let core = try await SoulbeetCoreHandle.open(
            config: FfiClientConfig(
                dbPath: data.appending(path: "library.sqlite").path,
                cacheDir: songs.relativePath,
                coverArtDir: artwork.relativePath,
                soulbeetBaseUrl: session.account.server.absoluteString,
                soulbeetAuth: .sessionCookie(token: session.token),
                navidrome: nil,
                deviceId: Self.deviceID(),
                deviceName: AppSettings.deviceName(in: defaults),
                platform: .android,  // The core has no iOS type.
                offlineOnly: AppSettings.isOfflineOnly(in: defaults),
                cachePolicy: FfiCachePolicy(
                    maxBytes: AppSettings.maxBytes(in: defaults),
                    coverArtMaxBytes: 268_435_456,
                    wifiOnlyAutoCache: true,
                    prefetchQueueCount: 0,
                    autoPinStarred: false,
                    autoPinWeeklyRadar: false,
                    autoPinActiveSeasonal: false,
                    autoPinDriveMix: false)))
        // Before anything else: the core must never look for downloads without it.
        core.setSharedAudioStorage(storage: storage)
        _ = try? await core.enforceCacheBudget()
        return core
    }

    func deleteEverything() throws {
        for folder in [data, artwork] {
            do { try FileManager.default.removeItem(at: folder) } catch CocoaError.fileNoSuchFile {}
        }
    }

    /// Not in backups, and readable while the phone is locked.
    private func prepareFolder() throws {
        try FileManager.default.createDirectory(
            at: data, withIntermediateDirectories: true,
            attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
        var folder = data
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try folder.setResourceValues(values)
    }

    static func deviceID() -> String {
        if let saved = UserDefaults.standard.string(forKey: "deviceID") { return saved }
        let new = UUID().uuidString.lowercased()
        UserDefaults.standard.set(new, forKey: "deviceID")
        return new
    }
}
