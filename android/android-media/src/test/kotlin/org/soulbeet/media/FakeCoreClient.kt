package org.soulbeet.media

import org.soulbeet.core.CatalogArtistListener
import org.soulbeet.core.CatalogSearchListener
import org.soulbeet.core.CoreEventListener
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiAutoBrowseNode
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiCachePolicy
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiClipAnswer
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiDiscardReply
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiDiscoveryMixSettings
import org.soulbeet.core.FfiDiscoveryPlay
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiEndlessResponse
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessState
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportRefusal
import org.soulbeet.core.FfiImportTags
import org.soulbeet.core.FfiLibraryPreferences
import org.soulbeet.core.FfiLibraryStats
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiNavidromeCredentials
import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxRow
import org.soulbeet.core.FfiOutboxSummary
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPendingPin
import org.soulbeet.core.FfiPickFound
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiRefusedDecision
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiMemberAccess
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberPlayer
import org.soulbeet.core.FfiShareBatchDetail
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareHistoryEntry
import org.soulbeet.core.FfiShareHistoryPage
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTargetCheck
import org.soulbeet.core.FfiShareTrackEntry
import org.soulbeet.core.FfiShareTracksRequest
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiSoulbeetAuth
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackPage
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.FfiVoiceMatchResult
import org.soulbeet.core.LibraryImportsListener
import org.soulbeet.core.SourcePickHandle
import org.soulbeet.core.SourcePickListener
import org.soulbeet.core.TransferEventListener
import org.soulbeet.corebindings.CoreClient
import java.text.Normalizer
import java.util.Locale
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.awaitCancellation

/**
 * In-memory [CoreClient] test double for JVM unit tests (loads zero native `.so` libraries).
 */
open class FakeCoreClient : CoreClient {
    var offlineOnlyFlag: Boolean = false
    var rootTabs: List<FfiAutoBrowseNode> = defaultFourRootTabs()
    val childrenByParent: MutableMap<String, List<FfiAutoBrowseNode>> = mutableMapOf()
    val tracksById: MutableMap<String, FfiTrack> = mutableMapOf()
    val albumsById: MutableMap<String, FfiAlbum> = mutableMapOf()
    val artistsById: MutableMap<String, FfiArtist> = mutableMapOf()
    val playlists: MutableList<FfiPlaylist> = mutableListOf()
    val offlineTracks: MutableList<FfiDownloadOutcome> = mutableListOf()
    val discoveryTracks: MutableList<FfiDiscoveryTrack> = mutableListOf()
    val coverArtPaths: MutableMap<String, String> = mutableMapOf()
    val enqueuedMutations: MutableList<FfiOutboxMutation> = mutableListOf()
    var persistedSession: FfiPersistedPlaybackSession? = null
    var returnTracksOutOfOrder: Boolean = false
    var enqueueMutationException: Exception? = null
    var onEnqueueMutationCallback: ((FfiOutboxMutation) -> Unit)? = null
    var voiceSearchHandler: (String) -> FfiVoiceMatchResult? = { null }
    var getOrFetchCoverArtHandler: (suspend (String, UInt?) -> String)? = null
    var coverArtLocalPathSyncCalls: Int = 0
    var playbackSourceHandler: (String, FfiAudioQualityProfile) -> FfiPlaybackSource = { _, _ ->
        throw FfiException.Offline("not cached")
    }
    val shareRecipients: MutableList<FfiShareRecipient> = mutableListOf()
    val shareHistoryEntries: MutableList<FfiShareHistoryEntry> = mutableListOf()
    val shareRequests: MutableList<FfiShareTracksRequest> = mutableListOf()
    var acceptSharesFlag: Boolean = true
    var listShareRecipientsHandler: (suspend (String?, String?) -> List<FfiShareRecipient>)? = null
    var checkShareTargetHandler: (suspend (String?, String?) -> FfiShareTargetCheck)? = null
    var shareTracksHandler: (suspend (FfiShareTracksRequest) -> FfiShareTracksResponse)? = null
    var getShareHistoryHandler: (suspend (FfiShareDirection, UInt?, UInt?) -> FfiShareHistoryPage)? = null
    var getAcceptSharesHandler: (suspend () -> Boolean)? = null
    var setAcceptSharesHandler: (suspend (Boolean) -> Boolean)? = null
    /** What the core knows, and what the server answers when it is asked. Null fails. */
    var oneStarDeletionKnown: Boolean? = false
    var oneStarDeletionServer: (suspend () -> Boolean?)? = null
    val oneStarDeletionWrites = CopyOnWriteArrayList<Boolean>()
    var endlessSettings: FfiEndlessSettings = FfiEndlessSettings(
        enabled = true,
        feel = FfiEndlessFeel.BALANCED,
        batchSize = 5u,
        triggerRemaining = 2u,
        includeDiscovery = false,
    )
    var sonicAvailableFlag: Boolean = false
    var endlessNextHandler: (suspend (FfiEndlessRequest) -> FfiEndlessResponse)? = null
    var startRadioHandler: (suspend (String?, String?, UInt) -> List<FfiEndlessTrack>)? = null
    var weatherCoordinates: Pair<Double?, Double?> = null to null
    var setWeatherCoordinatesCalls: Int = 0
    var syncContextualMixesIfStaleCalls: Int = 0
    var syncContextualMixesIfStaleHandler: (suspend (Boolean) -> Boolean)? = null
    val autoChildrenWithOfflineCalls: MutableList<Pair<String, Boolean>> = mutableListOf()
    var autoChildrenWithOfflineHandler: (suspend (String, Boolean) -> List<FfiAutoBrowseNode>)? = null
    var activeLocaleValue: String = "en"
    var localePreferenceValue: String? = null
    var localeDirty: Boolean = false
    val setActiveLocaleCalls: MutableList<String> = mutableListOf()
    val setLocalePreferenceCalls: MutableList<String?> = mutableListOf()
    var bootstrapResponse: FfiClientBootstrap? = null
    var fetchBootstrapHandler: (suspend () -> FfiClientBootstrap?)? = null
    var setLocalePreferenceHandler: (suspend (String?) -> Unit)? = null

    override fun autoRootTabs(): List<FfiAutoBrowseNode> = rootTabs

    /** Songs of the server that this phone has not synced yet. A null song never arrives. */
    val serverOnly = LinkedHashMap<String, FfiTrack?>()

    override suspend fun syncSongById(songId: String): FfiTrack? {
        if (songId !in serverOnly) return tracksById[songId]
        val song = serverOnly[songId] ?: awaitCancellation()
        return song.also { tracksById[songId] = it }
    }

    override suspend fun autoChildren(parentId: String): List<FfiAutoBrowseNode> =
        hydrateNodeCoverArtPaths(childrenByParent[parentId].orEmpty())

    override suspend fun autoChildrenWithOffline(
        parentId: String,
        offlineOnly: Boolean,
    ): List<FfiAutoBrowseNode> {
        autoChildrenWithOfflineCalls.add(parentId to offlineOnly)
        autoChildrenWithOfflineHandler?.let { return it(parentId, offlineOnly) }
        return hydrateNodeCoverArtPaths(childrenByParent[parentId].orEmpty())
    }

    private fun hydrateNodeCoverArtPaths(nodes: List<FfiAutoBrowseNode>): List<FfiAutoBrowseNode> =
        nodes.map { node ->
            if (node.coverArtLocalPath == null && node.coverArtId != null) {
                val localPath = coverArtPaths[node.coverArtId]
                if (localPath != null) node.copy(coverArtLocalPath = localPath) else node
            } else {
                node
            }
        }

    override fun isOfflineOnly(): Boolean = offlineOnlyFlag

    override fun setSharedAudioStorage(storage: org.soulbeet.core.SharedAudioStorage) = Unit

    override fun setOfflineOnly(offlineOnly: Boolean) {
        offlineOnlyFlag = offlineOnly
    }

    override fun coverArtLocalPathSync(coverArtId: String): String? {
        coverArtLocalPathSyncCalls++
        return coverArtPaths[coverArtId]
    }

    override suspend fun coverArtLocalPath(coverArtId: String): String? = coverArtPaths[coverArtId]

    var getTrackCalls = 0
    var getTracksByIdsCalls = 0

    override suspend fun getTrack(trackId: String): FfiTrack? {
        getTrackCalls++
        return tracksById[trackId]
    }

    override suspend fun getTracksByIds(ids: List<String>): List<FfiTrack> {
        getTracksByIdsCalls++
        val found = ids.mapNotNull { tracksById[it] }
        return if (returnTracksOutOfOrder) found.reversed() else found
    }

    override suspend fun getAlbum(albumId: String): FfiAlbum? = albumsById[albumId]

    override suspend fun getArtist(artistId: String): FfiArtist? = artistsById[artistId]

    override suspend fun recordListen(listen: org.soulbeet.core.FfiListen) = Unit
    override suspend fun syncResumePoints() = Unit
    override suspend fun resumeTiles(): List<org.soulbeet.core.FfiResumeTile> = emptyList()
    override suspend fun listPlaylists(): List<FfiPlaylist> = playlists.toList()

    override suspend fun deleteAlbumLocal(albumId: String): Boolean {
        val removed = albumsById.remove(albumId) != null
        tracksById.entries.removeAll { it.value.albumId == albumId }
        return removed
    }

    override suspend fun deletePlaylistLocal(playlistId: String): Boolean =
        playlists.removeAll { it.id == playlistId }

    override suspend fun deleteTracksLocal(songIds: List<String>): ULong {
        var removed = 0uL
        for (id in songIds) {
            if (tracksById.remove(id) != null) removed += 1uL
        }
        return removed
    }

    override suspend fun listOfflineTracks(): List<FfiDownloadOutcome> = offlineTracks.toList()

    override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> =
        if (pendingOnly) discoveryTracks.filter { it.status == "pending" } else discoveryTracks.toList()

    override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
        onEnqueueMutationCallback?.invoke(mutation)
        enqueueMutationException?.let { throw it }
        enqueuedMutations.add(mutation)
        return enqueuedMutations.size.toLong()
    }

    override suspend fun enqueueMutationWithKey(
        mutation: FfiOutboxMutation,
        idempotencyKey: String,
    ): Long = enqueueMutation(mutation)

    override suspend fun savePlaybackSession(session: FfiPersistedPlaybackSession) {
        persistedSession = session
    }

    override suspend fun loadPlaybackSession(): FfiPersistedPlaybackSession? = persistedSession

    override suspend fun voiceSearch(query: String): FfiVoiceMatchResult? = voiceSearchHandler(query)

    val voiceSearchCalls = mutableListOf<Pair<String, Boolean>>()
    override suspend fun voiceSearchWithOffline(query: String, offlineOnly: Boolean): FfiVoiceMatchResult? {
        voiceSearchCalls.add(query to offlineOnly)
        return voiceSearchHandler(query)
    }

    override suspend fun resolvePlaybackSource(
        trackId: String,
        profile: FfiAudioQualityProfile,
    ): FfiPlaybackSource = playbackSourceHandler(trackId, profile)

    var playbackSessionHeadersHandler: (String) -> List<FfiHttpHeader> = { error("Unexpected session lookup") }
    override suspend fun playbackSessionHeaders(url: String): List<FfiHttpHeader> = playbackSessionHeadersHandler(url)

    var streamSourceHandler: (String, FfiAudioQualityProfile) -> FfiPlaybackSource = { _, _ ->
        error("Unexpected stream")
    }
    override suspend fun resolveStreamSource(trackId: String, profile: FfiAudioQualityProfile): FfiPlaybackSource =
        streamSourceHandler(trackId, profile)

    val playbackSourceCalls = mutableListOf<Pair<String, Boolean>>()
    override suspend fun resolvePlaybackSourceWithOffline(
        trackId: String,
        profile: FfiAudioQualityProfile,
        offlineOnly: Boolean,
    ): FfiPlaybackSource {
        playbackSourceCalls.add(trackId to offlineOnly)
        return playbackSourceHandler(trackId, profile)
    }

    override fun close() = Unit

    // --- Unused interface stubs ---
    override suspend fun cachePolicy(): FfiCachePolicy = throw UnsupportedOperationException()
    override suspend fun cacheStats(): FfiCacheStats = throw UnsupportedOperationException()
    override suspend fun clearUnpinnedCache(): ULong = 0uL
    override suspend fun stopDownloads(items: List<String>) = Unit
    override suspend fun checkLibrary(items: List<String>) = Unit
    override suspend fun listedSongs(songs: List<FfiOnlineTrackMatch>): List<FfiTransferState?> = songs.map { null }
    override suspend fun missesSongsOf(album: FfiOnlineAlbumMatch, songs: List<FfiOnlineTrackMatch>) = false
    override suspend fun forgetLooks() = Unit
    override suspend fun followRequest(requestId: String, jobId: String, artist: String, title: String) = Unit
    override suspend fun waitingSources(jobId: String): FfiPickFound? = null
    override suspend fun dismissWaiting(jobId: String) = Unit
    override suspend fun changePassword(currentPassword: String, newPassword: String): String? = null
    override fun clearEventListener() = Unit
    override suspend fun clearNavidromeCredentials() = Unit
    override fun clearTransferListener() = Unit
    override suspend fun connectClaimActive() = Unit
    override suspend fun connectRenameDevice(name: String) = Unit
    override suspend fun connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) = Unit
    override suspend fun connectState(): FfiConnectState = throw UnsupportedOperationException()
    override suspend fun connectTransferPlaybackTo(targetDeviceId: String, snapshot: FfiPlaybackSnapshot, moveId: String?) = Unit
    override suspend fun connectTransfersWs() = Unit
    override suspend fun connectUpdateState(snapshot: FfiPlaybackSnapshot) = Unit
    override suspend fun connectUpdateStateForMember(snapshot: FfiPlaybackSnapshot, volume: Boolean?) = Unit
    override suspend fun connectWs(heartbeatIntervalSecs: ULong) = Unit
    override suspend fun deadLetterOutbox(): List<FfiOutboxRow> = emptyList()
    override suspend fun takeRefusedDecisions(): List<FfiRefusedDecision> = emptyList()
    override suspend fun drainOutboxLast() = Unit
    override suspend fun clearTransferHistory(items: List<String>): UInt = 0u
    override suspend fun discardDownloads(item: String, scope: String): FfiDiscardReply =
        throw UnsupportedOperationException()
    override suspend fun dismissTransfers(items: List<String>): UInt = 0u
    override suspend fun jobDiagnosis(jobId: String): FfiDiagnosis = throw UnsupportedOperationException()
    override suspend fun previewDiscard(item: String): FfiDiscardReply = throw UnsupportedOperationException()
    override suspend fun disconnectTransfersWs() = Unit
    override suspend fun disconnectWs() = Unit
    var downloadTrackHandler: (String, FfiAudioQualityProfile, Boolean) -> FfiDownloadOutcome = { _, _, _ ->
        throw UnsupportedOperationException()
    }

    override suspend fun downloadTrack(
        trackId: String,
        profile: FfiAudioQualityProfile,
        pinned: Boolean,
        pinSource: String?,
    ): FfiDownloadOutcome = downloadTrackHandler(trackId, profile, pinned)
    /** Staged songs of the server that this phone has no Discovery row for. */
    val stagedOnServer = mutableSetOf<String>()
    override suspend fun classifyDiscovery(trackId: String): Boolean? =
        if (trackId in stagedOnServer) true else getTrack(trackId)?.isDiscovery
    override suspend fun discoveryMixSettings(): FfiDiscoveryMixSettings? = null
    override suspend fun setDiscoveryMixSettings(
        expected: FfiDiscoveryMixSettings,
        updated: FfiDiscoveryMixSettings,
    ) = updated
    override fun discoveryHistorySync(): FfiDiscoveryHistory? = null
    override suspend fun discoveryHistory(): FfiDiscoveryHistory? = discoveryHistorySync()
    override suspend fun refreshDiscoveryHistory(): FfiDiscoveryHistory? = discoveryHistory()
    override suspend fun setDiscoveryHistory(expected: FfiDiscoveryHistory, enabled: Boolean) =
        expected.copy(enabled = enabled, generation = expected.generation + 1)
    override suspend fun enqueueDiscoveryPlay(play: FfiDiscoveryPlay): Boolean = false
    override suspend fun drainDiscoveryPlays(): Long? = null
    override suspend fun drainOutbox(): FfiDrainReport = FfiDrainReport(0uL, 0uL, 0uL, null)
    override suspend fun enforceCacheBudget(): ULong = 0uL
    override suspend fun fetchBootstrap(): FfiClientBootstrap? {
        val boot = fetchBootstrapHandler?.invoke() ?: bootstrapResponse
        if (boot != null && !localeDirty) {
            val normalized = boot.locale?.trim()?.takeIf {
                it.isNotEmpty() && !it.equals("auto", ignoreCase = true)
            }
            localePreferenceValue = normalized
            if (normalized != null) {
                activeLocaleValue = normalized
            }
        }
        return boot
    }
    override fun getActiveLocale(): String = activeLocaleValue
    override fun getLocalePreference(): String? = localePreferenceValue
    override fun setActiveLocale(bcp47: String) {
        setActiveLocaleCalls.add(bcp47)
        activeLocaleValue = bcp47
    }
    override suspend fun setLocalePreference(locale: String?) {
        setLocalePreferenceCalls.add(locale)
        val handler = setLocalePreferenceHandler
        if (handler != null) {
            handler(locale)
        } else {
            val normalized = locale?.trim()?.takeIf {
                it.isNotEmpty() && !it.equals("auto", ignoreCase = true)
            }
            localePreferenceValue = normalized
            if (normalized != null) {
                activeLocaleValue = normalized
            }
        }
    }
    override suspend fun fetchImportChoices(item: String): FfiMatchChoices =
        FfiMatchChoices(
            kind = FfiMatchKind.TRACK, candidates = emptyList(), missingTags = false, canSeparate = false,
            tags = FfiImportTags(artist = "", title = "", album = null, year = null), job = null,
        )
    override suspend fun getOrFetchCoverArt(coverArtId: String, size: UInt?): String =
        getOrFetchCoverArtHandler?.invoke(coverArtId, size) ?: coverArtPaths[coverArtId] ?: ""
    override suspend fun warmCoverArtCache(maxItems: UInt, size: UInt?): UInt = 0u
    override suspend fun libraryStats(): FfiLibraryStats = throw UnsupportedOperationException()
    override suspend fun listAlbums(artistId: String?): List<FfiAlbum> = albumsById.values.toList()
    override suspend fun listArtists(): List<FfiArtist> = artistsById.values.toList()
    override suspend fun listPinnedTargets(): List<FfiPinState> = emptyList()
    override suspend fun listStarredTracks(): List<FfiTrack> = tracksById.values.filter { it.starred }
    override suspend fun libraryInsights(): org.soulbeet.core.FfiLibraryInsights = throw UnsupportedOperationException()
    override suspend fun hasSynced(): Boolean = true
    override suspend fun hasMusicServer(): Boolean = true
    override suspend fun takeRefusedHearts(): List<org.soulbeet.core.RefusedHeart> = emptyList()
    override suspend fun takeRefusedDeletions(): List<org.soulbeet.core.RefusedDeletion> = emptyList()
    override suspend fun takeRefusedRatings(): List<org.soulbeet.core.RefusedRating> = emptyList()
    override suspend fun takeHeartOffWithUndo(songId: String) = Unit
    override suspend fun sendHeart(songId: String) = Unit
    override suspend fun isHeartAhead(songId: String): Boolean = false
    override suspend fun listTracksByAlbum(albumId: String): List<FfiTrack> =
        tracksById.values.filter { it.albumId == albumId }
    override suspend fun listTracksByPlaylist(playlistId: String): List<FfiTrack> = emptyList()
    override suspend fun listTracks(
        query: String?,
        sort: FfiTrackSort,
        ascending: Boolean,
        offlineOnly: Boolean,
        starredOnly: Boolean,
        limit: UInt,
        offset: UInt,
    ): FfiTrackPage {
        val trimmed = query?.trim().orEmpty()
        val queryTokens = if (trimmed.isNotEmpty()) {
            val tokens = tokenizeFolded(trimmed)
            if (tokens.isEmpty()) {
                return FfiTrackPage(tracks = emptyList(), totalCount = 0uL)
            }
            tokens
        } else {
            emptyList()
        }

        val offlineIds = if (offlineOnly) {
            offlineTracks.mapTo(HashSet()) { it.trackId }
        } else {
            emptySet()
        }

        val filtered = tracksById.values.filter { track ->
            if (offlineOnly && track.id !in offlineIds) return@filter false
            if (starredOnly && !track.starred) return@filter false
            if (queryTokens.isNotEmpty()) {
                val haystackTokens = tokenizeFolded(
                    "${track.title} ${track.artistName} ${track.albumName} ${track.genre.orEmpty()}",
                )
                queryTokens.all { qTok -> haystackTokens.any { it.startsWith(qTok) } }
            } else {
                true
            }
        }

        val tiebreaker = compareBy<FfiTrack>(
            { it.albumName.lowercase(Locale.ROOT) },
            { it.discNumber ?: 0L },
            { it.trackNumber ?: 0L },
            { it.title.lowercase(Locale.ROOT) },
            { it.id },
        )
        val comparator: Comparator<FfiTrack> = when (sort) {
            FfiTrackSort.TITLE -> compareBy<FfiTrack> { it.title.lowercase(Locale.ROOT) }
                .let { if (ascending) it else it.reversed() }
                .thenBy { it.artistName.lowercase(Locale.ROOT) }
                .then(tiebreaker)
            FfiTrackSort.ARTIST -> compareBy<FfiTrack> { it.artistName.lowercase(Locale.ROOT) }
                .let { if (ascending) it else it.reversed() }
                .then(tiebreaker)
            FfiTrackSort.ALBUM -> compareBy<FfiTrack> { it.albumName.lowercase(Locale.ROOT) }
                .let { if (ascending) it else it.reversed() }
                .thenBy { it.discNumber ?: 0L }
                .thenBy { it.trackNumber ?: 0L }
                .thenBy { it.title.lowercase(Locale.ROOT) }
                .thenBy { it.id }
            FfiTrackSort.RECENTLY_ADDED -> compareBy<FfiTrack> { it.updatedAt }
                .let { if (ascending) it else it.reversed() }
                .then(tiebreaker)
            FfiTrackSort.PLAY_COUNT -> compareBy<FfiTrack> { it.playCount }
                .let { if (ascending) it else it.reversed() }
                .then(tiebreaker)
            FfiTrackSort.RATING -> compareBy<FfiTrack> { it.userRating }
                .let { if (ascending) it else it.reversed() }
                .then(tiebreaker)
            FfiTrackSort.YEAR -> compareBy<FfiTrack> { it.year == null }
                .then(
                    compareBy<FfiTrack> { it.year ?: 0L }
                        .let { if (ascending) it else it.reversed() },
                )
                .then(tiebreaker)
            FfiTrackSort.DURATION -> compareBy<FfiTrack> { it.durationSecs }
                .let { if (ascending) it else it.reversed() }
                .then(tiebreaker)
        }

        val sorted = filtered.sortedWith(comparator)
        val clampedLimit = (if (limit == 0u) 100u else limit).coerceIn(1u, 500u).toInt()
        val off = offset.toInt().coerceAtLeast(0)
        val page = if (off >= sorted.size) emptyList() else sorted.drop(off).take(clampedLimit)
        return FfiTrackPage(tracks = page, totalCount = sorted.size.toULong())
    }

    private fun tokenizeFolded(input: String): List<String> {
        val decomposed = Normalizer.normalize(input, Normalizer.Form.NFD)
        val stripped = COMBINING_MARKS_REGEX.replace(decomposed, "").lowercase(Locale.ROOT)
        return NON_ALNUM_REGEX.split(stripped).filter { it.isNotEmpty() }.take(16)
    }
    override fun openSourcePick(
        target: FfiPickTarget,
        found: FfiPickFound?,
        listener: SourcePickListener,
    ): SourcePickHandle = throw UnsupportedOperationException()
    override suspend fun directSearchServices(): List<FfiDirectService> = emptyList()

    override suspend fun outboxSummary(): FfiOutboxSummary = FfiOutboxSummary(0uL, 0uL, null, null)
    override suspend fun pendingOutbox(): List<FfiOutboxRow> = emptyList()
    override suspend fun pin(target: FfiPinTarget): List<String> = emptyList()
    override suspend fun pendingManualPinTracks(target: FfiPinTarget): FfiPendingPin = FfiPendingPin(emptyList(), emptyList(), false)
    override suspend fun stopPinDownload(target: FfiPinTarget): Boolean = false
    override suspend fun nextPinRetryAt(): Long? = null
    override suspend fun prefetchQueue(
        queueTrackIds: List<String>,
        currentIndex: UInt,
        profile: FfiAudioQualityProfile,
        isWifi: Boolean,
    ): List<String> = emptyList()
    override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) = Unit
    override fun setLibraryImportsListener(listener: LibraryImportsListener?) = Unit
    override fun showLibraryImports(isShown: Boolean) = Unit
    override fun refreshLibraryImports() = Unit
    override fun showImportKind(importId: String, kind: FfiOpenKind) = Unit
    override fun turnImportSong(importId: String, forward: Boolean) = Unit
    override fun readImportSongsAgain(importId: String) = Unit
    override suspend fun controlLibraryImport(importId: String, control: FfiImportControl, heldMs: ULong): FfiImportRefusal? = null
    override suspend fun importLibrarySong(importId: String, songId: String, choice: FfiImportChoice, heldMs: ULong): FfiImportRefusal? = null
    override suspend fun removeLibrarySong(importId: String, songId: String, heldMs: ULong): FfiImportRefusal? = null
    override suspend fun retryDeadLetters(): ULong = 0uL
    override suspend fun runAutoCacheRules(
        profile: FfiAudioQualityProfile,
        isWifi: Boolean,
    ): List<String> = emptyList()
    override suspend fun search(query: String, limit: UInt): FfiSearchResults =
        throw UnsupportedOperationException()
    override suspend fun searchLocal(query: String, limit: UInt): FfiSearchResults =
        throw UnsupportedOperationException()
    override suspend fun searchRemote(
        query: String,
        provider: String?,
        limit: UInt,
        more: CatalogSearchListener,
    ): FfiRemoteCatalogResults = throw UnsupportedOperationException()
    override suspend fun catalogCover(releaseMbid: String, releaseGroupMbid: String?): ByteArray? = null
    override suspend fun findClips(ask: FfiClipAsk): FfiClipAnswer = error("nobody has clips")
    override suspend fun getRemoteAlbum(albumId: String, title: String): FfiRemoteAlbumDetail =
        throw UnsupportedOperationException()
    override suspend fun getRemoteArtist(
        artistId: String,
        name: String?,
        more: CatalogArtistListener,
    ): FfiRemoteArtistDetail = throw UnsupportedOperationException()
    override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch): String =
        throw UnsupportedOperationException()
    override suspend fun setCachePolicy(policy: FfiCachePolicy) = Unit
    override fun setEventListener(listener: CoreEventListener) = Unit
    override suspend fun setNavidromeCredentials(creds: FfiNavidromeCredentials) = Unit
    override suspend fun setSoulbeetAuth(auth: FfiSoulbeetAuth) = Unit
    override suspend fun renewSoulbeetAuth(expected: FfiSoulbeetAuth, renewed: FfiSoulbeetAuth) = true
    override fun setTransferListener(listener: TransferEventListener) = Unit
    override suspend fun getMixesValidUntilUnixMs(): Long? = null
    override fun setWeatherCoordinates(lat: Double?, lon: Double?) {
        setWeatherCoordinatesCalls++
        weatherCoordinates = lat to lon
    }
    override suspend fun syncContextualMixesIfStale(force: Boolean): Boolean {
        syncContextualMixesIfStaleCalls++
        return syncContextualMixesIfStaleHandler?.invoke(force) ?: false
    }
    override suspend fun shutdown() = Unit
    override suspend fun syncNow(forceFull: Boolean): FfiSyncReport =
        throw UnsupportedOperationException()
    override suspend fun transferSnapshot(): FfiTransferSnapshot = FfiTransferSnapshot(
        connected = false,
        freshness = FfiFreshness.OFF,
        items = emptyList(),
        groups = emptyList(),
        history = emptyList(),
        activeCount = 0u,
        needsAttentionCount = 0u,
    )
    override suspend fun unpin(target: FfiPinTarget): ULong = 0uL

    // --- Track & Album Sharing ---

    override suspend fun listShareRecipients(
        songId: String?,
        albumId: String?,
    ): List<FfiShareRecipient> =
        listShareRecipientsHandler?.invoke(songId, albumId) ?: shareRecipients.toList()

    override suspend fun checkShareTarget(
        songId: String?,
        albumId: String?,
    ): FfiShareTargetCheck =
        checkShareTargetHandler?.invoke(songId, albumId) ?: FfiShareTargetCheck(
            recipients = listShareRecipients(songId, albumId),
            shareableTrackCount = 1u,
            unshareableTrackCount = 0u,
            blockedReason = null,
            blockedMessage = null,
        )

    override suspend fun shareTracks(request: FfiShareTracksRequest): FfiShareTracksResponse {
        shareRequests.add(request)
        shareTracksHandler?.let { return it(request) }
        val albumId = request.albumId
        val resolvedSongIds = if (!albumId.isNullOrBlank()) {
            tracksById.values.filter { it.albumId == albumId }.map { it.id }
                .ifEmpty { listOf(albumId) }
        } else {
            request.songIds
        }
        val recipientNames = shareRecipients.associate { it.userId to it.username }
        val status = if (request.dryRun) "would_share" else "shared"
        val entries = resolvedSongIds.flatMap { songId ->
            val track = tracksById[songId]
            request.recipientUserIds.map { recipientId ->
                FfiShareTrackEntry(
                    songId = songId,
                    title = track?.title ?: "Track $songId",
                    artist = track?.artistName ?: "Artist $songId",
                    album = track?.albumName ?: "Album $songId",
                    recipientUserId = recipientId,
                    recipientUsername = recipientNames[recipientId] ?: recipientId,
                    status = status,
                    linkMode = "hardlink",
                    targetPath = null,
                    targetSongId = if (request.dryRun) null else "$songId-$recipientId",
                    error = null,
                    warnings = emptyList(),
                )
            }
        }
        return FfiShareTracksResponse(
            batchId = "fake-batch-${shareRequests.size}",
            dryRun = request.dryRun,
            sharedCount = entries.size.toULong(),
            alreadyInLibraryCount = 0uL,
            failedCount = 0uL,
            scanStatus = if (request.dryRun) null else "completed",
            entries = entries,
        )
    }

    override suspend fun getShareHistory(
        direction: FfiShareDirection,
        limit: UInt?,
        offset: UInt?,
    ): FfiShareHistoryPage {
        getShareHistoryHandler?.let { return it(direction, limit, offset) }
        val off = (offset ?: 0u).toInt().coerceAtLeast(0)
        val cap = (limit ?: 50u).coerceIn(1u, 100u).toInt()
        val pageEntries = if (off >= shareHistoryEntries.size) {
            emptyList()
        } else {
            shareHistoryEntries.drop(off).take(cap)
        }
        val nextCursor = if (off + pageEntries.size < shareHistoryEntries.size) {
            (off + pageEntries.size).toString()
        } else {
            null
        }
        return FfiShareHistoryPage(
            entries = pageEntries,
            nextCursor = nextCursor,
        )
    }

    override suspend fun getLibraryPreferences() = FfiLibraryPreferences(getAcceptShares(), null)
    override suspend fun setLrclibWordTiming(enabled: Boolean) = enabled

    override suspend fun memberAccess() = FfiMemberAccess("", emptyList())
    override suspend fun memberPlayers() = emptyList<FfiMemberPlayer>()
    override suspend fun grantMember(revision: String, deviceId: String, username: String): FfiMemberAccess =
        throw UnsupportedOperationException()
    override suspend fun revokeMember(revision: String, grantId: String): FfiMemberAccess =
        throw UnsupportedOperationException()
    override suspend fun controlMember(grantId: String, session: String, action: FfiMemberAction): Unit =
        throw UnsupportedOperationException()

    override suspend fun getAcceptShares(): Boolean =
        getAcceptSharesHandler?.invoke() ?: acceptSharesFlag

    override suspend fun setAcceptShares(acceptShares: Boolean): Boolean =
        setAcceptSharesHandler?.invoke(acceptShares) ?: run {
            acceptSharesFlag = acceptShares
            acceptSharesFlag
        }

    override fun oneStarDeletion(): Boolean? = oneStarDeletionKnown

    override fun oneStarDeletionRead(): Boolean? = oneStarDeletionKnown

    override suspend fun refreshOneStarDeletion(): Boolean? {
        val ask = oneStarDeletionServer ?: return oneStarDeletionKnown
        oneStarDeletionKnown = runCatching { ask() }.onFailure { oneStarDeletionKnown = null }.getOrThrow()
        return oneStarDeletionKnown
    }

    override suspend fun setOneStarDeletion(on: Boolean) {
        oneStarDeletionWrites += on
        oneStarDeletionKnown = on
    }

    // --- Endless Continuation, Radio & Sonic ---

    val endlessNextScopes = mutableListOf<Boolean>()

    override suspend fun endlessNextWithOffline(req: FfiEndlessRequest, offlineOnly: Boolean): FfiEndlessResponse {
        endlessNextScopes += offlineOnly
        return endlessNext(req)
    }

    override suspend fun endlessNext(req: FfiEndlessRequest): FfiEndlessResponse =
        endlessNextHandler?.invoke(req) ?: FfiEndlessResponse(
            tracks = emptyList(),
            feel = req.feel ?: endlessSettings.feel,
            usedSonic = sonicAvailableFlag,
        )

    override suspend fun startRadio(
        seedSongId: String?,
        seedArtist: String?,
        limit: UInt,
    ): List<FfiEndlessTrack> =
        startRadioHandler?.invoke(seedSongId, seedArtist, limit) ?: emptyList()

    override suspend fun syncEndlessSettings(
        previous: FfiEndlessSettings,
        edit: FfiEndlessSettings?,
        replay: Boolean,
        useLocal: Boolean?,
    ): FfiEndlessState {
        endlessSettings = edit ?: endlessSettings
        return FfiEndlessState(endlessSettings, FfiEndlessSync.CURRENT)
    }

    override suspend fun isSonicAvailable(): Boolean = sonicAvailableFlag

    override suspend fun listNotifications(
        limit: UInt?,
        offset: UInt?,
        unreadOnly: Boolean?,
    ): FfiNotificationListPage =
        FfiNotificationListPage(items = emptyList(), unreadCount = 0uL, nextCursor = null, newestId = null)

    override suspend fun getUnreadNotificationCount(): ULong = 0uL

    override suspend fun markNotificationsRead(ids: List<String>, all: Boolean): ULong = 0uL

    override suspend fun markAllNotificationsRead(upTo: String?): ULong = 0uL

    override suspend fun dismissNotifications(ids: List<String>, all: Boolean): ULong = 0uL

    override suspend fun getShareBatch(
        batchId: String,
        recipientUserId: String?,
    ): FfiShareBatchDetail = throw UnsupportedOperationException()

    companion object {
        private val COMBINING_MARKS_REGEX = Regex("\\p{Mn}+")
        private val NON_ALNUM_REGEX = Regex("[^\\p{L}\\p{N}]+")

        fun defaultFourRootTabs(): List<FfiAutoBrowseNode> = listOf(
            browseNode(AutoBrowseTree.TAB_FOR_YOU, "For You", FfiAutoNodeKind.TAB, playable = false, browsable = true),
            browseNode(AutoBrowseTree.TAB_PLAYLISTS, "Playlists", FfiAutoNodeKind.TAB, playable = false, browsable = true),
            browseNode(AutoBrowseTree.TAB_LIBRARY, "Library", FfiAutoNodeKind.TAB, playable = false, browsable = true),
            browseNode(AutoBrowseTree.TAB_RADIO, "Radio", FfiAutoNodeKind.TAB, playable = false, browsable = true),
        )

        fun browseNode(
            id: String,
            title: String,
            kind: FfiAutoNodeKind,
            subtitle: String? = null,
            playable: Boolean = kind == FfiAutoNodeKind.TRACK,
            browsable: Boolean = kind != FfiAutoNodeKind.TRACK && kind != FfiAutoNodeKind.RADIO_SEED,
            coverArtId: String? = null,
            isOfflineReady: Boolean = false,
            isPendingDiscovery: Boolean = false,
            groupTitle: String? = null,
            groupKind: org.soulbeet.core.FfiAutoBrowseGroupKind? = null,
            sleeveSlug: String? = null,
        ): FfiAutoBrowseNode = FfiAutoBrowseNode(
            id = id,
            title = title,
            subtitle = subtitle,
            kind = kind,
            playable = playable,
            browsable = browsable,
            coverArtId = coverArtId,
            coverArtLocalPath = null,
            isOfflineReady = isOfflineReady,
            isPendingDiscovery = isPendingDiscovery,
            groupTitle = groupTitle,
            groupKind = groupKind,
            sleeveSlug = sleeveSlug,
        )

        fun sampleTrack(
            id: String,
            title: String = "Track $id",
            artist: String = "Artist $id",
            album: String = "Album $id",
            durationSecs: Long = 200L,
            coverArtId: String? = "art-$id",
            starred: Boolean = false,
            userRating: Long = 0L,
            isDiscovery: Boolean = false,
            rgTrackGain: Float? = null,
            rgAlbumGain: Float? = null,
            rgTrackPeak: Float? = null,
            rgAlbumPeak: Float? = null,
        ): FfiTrack = FfiTrack(
            id = id,
            title = title,
            artistId = "ar-$id",
            artistName = artist,
            albumId = "al-$id",
            albumName = album,
            trackNumber = 1L,
            discNumber = 1L,
            durationSecs = durationSecs,
            year = 2024L,
            genre = "Electronic",
            bitRate = 320L,
            suffix = "flac",
            contentType = "audio/flac",
            sizeBytes = 10_000_000L,
            coverArtId = coverArtId,
            path = "/music/$id.flac",
            starred = starred,
            userRating = userRating,
            playCount = 0L,
            lastPlayedAt = null,
            musicbrainzId = null,
            isDiscovery = isDiscovery,
            rgTrackGain = rgTrackGain,
            rgAlbumGain = rgAlbumGain,
            rgTrackPeak = rgTrackPeak,
            rgAlbumPeak = rgAlbumPeak,
            updatedAt = 1_700_000_000L,
        )
    }
}
