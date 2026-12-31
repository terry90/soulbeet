package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SettingNotSaved
import org.soulbeet.app.data.ShareController
import org.soulbeet.app.data.ShareScanStatusTone
import org.soulbeet.app.data.extractServerJsonMessage
import org.soulbeet.app.data.formatShareError
import org.soulbeet.app.data.formatShareLinkMode
import org.soulbeet.app.data.formatShareScanStatus
import org.soulbeet.app.data.formatShareTimestamp
import org.soulbeet.core.CatalogArtistListener
import org.soulbeet.core.CatalogSearchListener
import org.soulbeet.core.CoreEventListener
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiAutoBrowseNode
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
import java.time.ZoneOffset

@OptIn(ExperimentalCoroutinesApi::class)
class ShareViewModelTest {

    private class Harness(
        scope: TestScope,
        initialState: AppUiState = AppUiState(config = PersistedAppConfig(username = "alice")),
        var core: FakeShareCoreClient = FakeShareCoreClient(),
    ) {
        val state = MutableStateFlow(initialState)
        val notices = mutableListOf<Pair<String, Boolean>>()
        val dispatcher = StandardTestDispatcher(scope.testScheduler)
        val controller = ShareController(
            scope = scope,
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            coreProvider = { core },
            onNotice = { msg, isError -> notices.add(msg to isError) },
            ioDispatcher = { dispatcher },
        )
    }

    private fun sampleTrack(
        id: String = "song-1",
        title: String = "Midnight City",
        artist: String = "M83",
        album: String = "Hurry Up, We're Dreaming",
        isDiscovery: Boolean = false,
    ): FfiTrack = FfiTrack(
        id = id,
        title = title,
        artistId = "ar-1",
        artistName = artist,
        albumId = "al-1",
        albumName = album,
        trackNumber = 1L,
        discNumber = 1L,
        durationSecs = 243L,
        year = 2011L,
        genre = "Synthpop",
        bitRate = 320L,
        suffix = "flac",
        contentType = "audio/flac",
        sizeBytes = 25_000_000L,
        coverArtId = "cov-1",
        path = "/music/song-1.flac",
        starred = false,
        userRating = 0L,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = isDiscovery,
        rgTrackGain = null,
        rgAlbumGain = null,
        rgTrackPeak = null,
        rgAlbumPeak = null,
        updatedAt = 1_700_000_000L,
    )

    private fun sampleAlbumDetail(
        albumId: String = "al-1",
        title: String = "Hurry Up, We're Dreaming",
        kind: ContainerKind = ContainerKind.ALBUM,
        tracks: List<FfiTrack> = listOf(sampleTrack("song-1"), sampleTrack("song-2")),
    ): ContainerDetailUi = ContainerDetailUi(
        id = albumId,
        kind = kind,
        title = title,
        subtitle = "M83 · 2011",
        coverArtId = "cov-al-1",
        pinTarget = FfiPinTarget.Album(albumId),
        isPinned = false,
        tracks = tracks,
    )

    private fun sampleHistoryEntry(
        id: String,
        sender: String,
        recipient: String,
        title: String = "Track $id",
        origin: String = "ui",
    ): FfiShareHistoryEntry = FfiShareHistoryEntry(
        id = id,
        batchId = "batch-$id",
        senderUserId = "u-$sender",
        senderUsername = sender,
        recipientUserId = "u-$recipient",
        recipientUsername = recipient,
        sourceSongId = "src-$id",
        targetSongId = "tgt-$id",
        sourcePath = "/src/$id.flac",
        targetPath = "/tgt/$id.flac",
        artist = "Artist $id",
        album = "Album $id",
        title = title,
        linkMode = "hardlink",
        origin = origin,
        createdAt = "2026-05-01T14:30:00Z",
    )

    @Test
    fun openShareTrackLoadsRecipientsAndBlocksDiscoveryAndOfflineMode() = runTest {
        val h = Harness(this)
        h.core.shareRecipients.addAll(
            listOf(
                FfiShareRecipient(userId = "u-bob", username = "bob", ownedTrackCount = null, totalTrackCount = null),
                FfiShareRecipient(userId = "u-claire", username = "claire", ownedTrackCount = null, totalTrackCount = null),
            ),
        )

        // 1. Discovery track is ignored
        h.controller.openShareTrack(sampleTrack(id = "disc-1", isDiscovery = true))
        advanceUntilIdle()
        assertNull(h.state.value.shareSheet)

        // 2. Offline-only mode blocks opening and shows error notice
        h.state.update { it.copy(config = it.config.copy(offlineOnly = true)) }
        h.controller.openShareTrack(sampleTrack(id = "song-1", isDiscovery = false))
        advanceUntilIdle()
        assertNull(h.state.value.shareSheet)
        assertEquals(
            listOf(ShareController.OFFLINE_SHARE_MESSAGE to true),
            h.notices,
        )

        // 3. Online owned track opens sheet and loads recipients
        h.state.update { it.copy(config = it.config.copy(offlineOnly = false)) }
        h.controller.openShareTrack(sampleTrack(id = "song-1", title = "Intro", artist = "M83"))
        assertTrue(h.state.value.shareSheet?.isLoadingRecipients == true)
        advanceUntilIdle()

        val sheet = h.state.value.shareSheet
        assertNotNull(sheet)
        assertEquals(
            ShareTarget.Track(
                songId = "song-1",
                title = "Intro",
                artist = "M83",
                album = "Hurry Up, We're Dreaming",
            ),
            sheet!!.target,
        )
        assertFalse(sheet.isLoadingRecipients)
        assertNull(sheet.recipientsError)
        assertEquals(2, sheet.recipients.size)
        assertEquals(listOf("song-1" to null), h.core.recipientQueries)
    }

    @Test
    fun openShareTrackAndAlbumRespectRecipientOwnershipStatus() = runTest {
        val h = Harness(this)
        h.core.shareRecipients.addAll(
            listOf(
                FfiShareRecipient("u-bob", "bob", ownedTrackCount = 2u, totalTrackCount = 2u),
                FfiShareRecipient("u-claire", "claire", ownedTrackCount = 1u, totalTrackCount = 2u),
                FfiShareRecipient("u-dave", "dave", ownedTrackCount = 0u, totalTrackCount = 2u),
            ),
        )

        h.controller.openShareAlbum(sampleAlbumDetail(albumId = "album-7"))
        advanceUntilIdle()
        assertEquals(listOf(null to "album-7"), h.core.recipientQueries)

        // Toggling a recipient who already owns all tracks is ignored
        h.controller.toggleShareRecipient("u-bob")
        assertTrue(h.state.value.shareSheet!!.selectedRecipientIds.isEmpty())

        // Select all selects partial + non-owning recipients only
        h.controller.selectAllShareRecipients()
        assertEquals(
            setOf("u-claire", "u-dave"),
            h.state.value.shareSheet!!.selectedRecipientIds,
        )

        // Reload failure clears stale selections and blocks submission
        h.core.listShareRecipientsHandler = { _, _ ->
            throw FfiException.ServerHttp(500u, """{"message":"boom"}""")
        }
        h.controller.retryLoadShareRecipients()
        assertTrue(h.state.value.shareSheet!!.isLoadingRecipients)
        h.controller.submitShare()
        assertTrue(h.core.shareRequests.isEmpty())
        advanceUntilIdle()
        assertTrue(h.state.value.shareSheet!!.selectedRecipientIds.isEmpty())
        assertEquals("boom", h.state.value.shareSheet!!.recipientsError)

        h.controller.retryLoadShareRecipients()
        assertTrue(h.state.value.shareSheet!!.isLoadingRecipients)
        assertEquals("it stays while it is tried again", "boom", h.state.value.shareSheet!!.recipientsError)
    }

    @Test
    fun openShareTrackIgnoresStaleRecipientResponseAfterClose() = runTest {
        val h = Harness(this)
        val pending = CompletableDeferred<List<FfiShareRecipient>>()
        h.core.listShareRecipientsHandler = { _, _ -> pending.await() }

        h.controller.openShareTrack(sampleTrack("song-1"))
        runCurrent()
        assertNotNull(h.state.value.shareSheet)

        h.controller.closeShareSheet()
        assertNull(h.state.value.shareSheet)

        pending.complete(listOf(FfiShareRecipient("u-bob", "bob", null, null)))
        advanceUntilIdle()
        assertNull(h.state.value.shareSheet)
    }

    @Test
    fun openShareAlbumSendsAlbumIdWithEmptySongIds() = runTest {
        val h = Harness(this)
        h.core.shareRecipients.add(FfiShareRecipient("u-bob", "bob", null, null))

        // Non-album container is ignored
        h.controller.openShareAlbum(sampleAlbumDetail(kind = ContainerKind.USER_PLAYLIST))
        assertNull(h.state.value.shareSheet)

        // Empty album is ignored
        h.controller.openShareAlbum(sampleAlbumDetail(tracks = emptyList()))
        assertNull(h.state.value.shareSheet)

        // Discovery-only album is ignored
        h.controller.openShareAlbum(
            sampleAlbumDetail(
                tracks = listOf(
                    sampleTrack("disc-1", isDiscovery = true),
                    sampleTrack("disc-2", isDiscovery = true),
                ),
            ),
        )
        assertNull(h.state.value.shareSheet)

        // Valid album opens sheet, selects recipient, and submits albumId with empty songIds
        h.controller.openShareAlbum(sampleAlbumDetail(albumId = "album-42"))
        advanceUntilIdle()

        val target = h.state.value.shareSheet?.target as? ShareTarget.Album
        assertNotNull(target)
        assertEquals("album-42", target!!.albumId)
        assertEquals(2, target.trackCount)

        h.controller.toggleShareRecipient("u-bob")
        h.controller.submitShare()
        advanceUntilIdle()

        assertEquals(1, h.core.shareRequests.size)
        val req = h.core.shareRequests.single()
        assertEquals(emptyList<String>(), req.songIds)
        assertEquals("album-42", req.albumId)
        assertEquals(listOf("u-bob"), req.recipientUserIds)
        assertFalse(req.dryRun)
        assertNotNull(h.state.value.shareSheet?.result)
    }

    @Test
    fun submitShareHandlesMultiRecipientSelectionPartialFailuresAndHttpErrors() = runTest {
        val h = Harness(this)
        h.core.shareRecipients.addAll(
            listOf(
                FfiShareRecipient("u-bob", "bob", null, null),
                FfiShareRecipient("u-claire", "claire", null, null),
            ),
        )

        h.controller.openShareTrack(sampleTrack("song-9"))
        advanceUntilIdle()

        h.controller.selectAllShareRecipients()
        assertEquals(setOf("u-bob", "u-claire"), h.state.value.shareSheet?.selectedRecipientIds)
        h.controller.clearShareRecipients()
        assertTrue(h.state.value.shareSheet!!.selectedRecipientIds.isEmpty())

        // Submit with empty selection is a no-op
        h.controller.submitShare()
        advanceUntilIdle()
        assertTrue(h.core.shareRequests.isEmpty())

        // Select both recipients and test ServerHttp JSON error extraction
        h.controller.selectAllShareRecipients()
        h.core.shareTracksHandler = {
            throw FfiException.ServerHttp(
                status = 403u,
                body = """{"message":"Recipient disabled incoming shares"}""",
            )
        }
        h.controller.submitShare()
        advanceUntilIdle()

        assertFalse(h.state.value.shareSheet!!.isSubmitting)
        assertNull(h.state.value.shareSheet!!.result)
        assertEquals("Recipient disabled incoming shares", h.state.value.shareSheet!!.submitError)
        assertEquals("Recipient disabled incoming shares" to true, h.notices.last())

        // Prevent double-submit while in-flight and verify partial failure result handling
        val gate = CompletableDeferred<FfiShareTracksResponse>()
        var callCount = 0
        h.core.shareTracksHandler = {
            callCount++
            gate.await()
        }

        h.controller.submitShare()
        h.controller.submitShare()
        runCurrent()
        assertEquals(1, callCount)
        assertTrue(h.state.value.shareSheet!!.isSubmitting)

        gate.complete(
            FfiShareTracksResponse(
                batchId = "batch-partial",
                dryRun = false,
                sharedCount = 1uL,
                alreadyInLibraryCount = 0uL,
                failedCount = 1uL,
                scanStatus = "completed",
                entries = listOf(
                    FfiShareTrackEntry(
                        songId = "song-9",
                        title = "Midnight City",
                        artist = "M83",
                        album = "Hurry Up",
                        recipientUserId = "u-bob",
                        recipientUsername = "bob",
                        status = "shared",
                        linkMode = "hardlink",
                        targetPath = null,
                        targetSongId = "song-9-bob",
                        error = null,
                        warnings = emptyList(),
                    ),
                    FfiShareTrackEntry(
                        songId = "song-9",
                        title = "Midnight City",
                        artist = "M83",
                        album = "Hurry Up",
                        recipientUserId = "u-claire",
                        recipientUsername = "claire",
                        status = "failed",
                        linkMode = null,
                        targetPath = null,
                        targetSongId = null,
                        error = "Disk full",
                        warnings = emptyList(),
                    ),
                ),
            ),
        )
        advanceUntilIdle()

        val result = h.state.value.shareSheet!!.result
        assertNotNull(result)
        assertEquals(1uL, result!!.sharedCount)
        assertEquals(1uL, result.failedCount)
        assertEquals("Shared 1, 1 failed" to true, h.notices.last())
    }

    @Test
    fun shareHistoryFiltersByDirectionAndGuardsStaleResponses() = runTest {
        val h = Harness(this)
        val requestedDirections = mutableListOf<FfiShareDirection>()
        val incomingEntry = sampleHistoryEntry("h-in", sender = "bob", recipient = "alice")
        val outgoingEntry = sampleHistoryEntry("h-out", sender = "alice", recipient = "claire")
        val migratedEntry = sampleHistoryEntry("h-mig", sender = "alice", recipient = "bob", origin = "migration")

        h.core.getShareHistoryHandler = { direction, _, _ ->
            requestedDirections.add(direction)
            val entries = when (direction) {
                FfiShareDirection.ALL -> listOf(incomingEntry, outgoingEntry, migratedEntry)
                FfiShareDirection.INCOMING -> listOf(incomingEntry)
                FfiShareDirection.OUTGOING -> listOf(outgoingEntry)
            }
            FfiShareHistoryPage(entries = entries, nextCursor = null)
        }

        h.controller.openShareHistory()
        advanceUntilIdle()
        assertTrue(h.state.value.shareHistory.isOpen)
        assertEquals(FfiShareDirection.ALL, h.state.value.shareHistory.direction)
        assertEquals(3, h.state.value.shareHistory.entries.size)

        h.controller.setShareHistoryDirection(FfiShareDirection.INCOMING)
        advanceUntilIdle()
        assertEquals(FfiShareDirection.INCOMING, h.state.value.shareHistory.direction)
        assertEquals(listOf(incomingEntry), h.state.value.shareHistory.entries)

        h.controller.setShareHistoryDirection(FfiShareDirection.OUTGOING)
        advanceUntilIdle()
        assertEquals(FfiShareDirection.OUTGOING, h.state.value.shareHistory.direction)
        assertEquals(listOf(outgoingEntry), h.state.value.shareHistory.entries)

        assertEquals(
            listOf(FfiShareDirection.ALL, FfiShareDirection.INCOMING, FfiShareDirection.OUTGOING),
            requestedDirections,
        )

        h.controller.closeShareHistory()
        assertFalse(h.state.value.shareHistory.isOpen)
    }

    @Test
    fun shareHistoryClearsStaleEntriesOnDirectionSwitchBeforeFetchCompletes() = runTest {
        val h = Harness(this)
        val allEntry = sampleHistoryEntry("h-all", sender = "alice", recipient = "claire")
        val incomingEntry = sampleHistoryEntry("h-in", sender = "bob", recipient = "alice")

        h.core.getShareHistoryHandler = { _, _, _ ->
            FfiShareHistoryPage(entries = listOf(allEntry), nextCursor = null)
        }
        h.controller.openShareHistory()
        advanceUntilIdle()
        assertEquals(listOf(allEntry), h.state.value.shareHistory.entries)

        val pendingIncoming = CompletableDeferred<FfiShareHistoryPage>()
        h.core.getShareHistoryHandler = { _, _, _ -> pendingIncoming.await() }

        h.controller.setShareHistoryDirection(FfiShareDirection.INCOMING)
        assertEquals(FfiShareDirection.INCOMING, h.state.value.shareHistory.direction)
        assertTrue(h.state.value.shareHistory.entries.isEmpty())
        assertTrue(h.state.value.shareHistory.isLoading)
        assertNull(h.state.value.shareHistory.error)

        runCurrent()
        assertTrue(h.state.value.shareHistory.entries.isEmpty())

        pendingIncoming.complete(FfiShareHistoryPage(entries = listOf(incomingEntry), nextCursor = null))
        advanceUntilIdle()
        assertEquals(listOf(incomingEntry), h.state.value.shareHistory.entries)
        assertFalse(h.state.value.shareHistory.isLoading)
    }

    @Test
    fun shareHistoryKeepsItsFailureWhileTheSameListIsTriedAgain() = runTest {
        val h = Harness(this)
        h.core.getShareHistoryHandler = { _, _, _ -> throw FfiException.Http("Timed out") }
        h.controller.openShareHistory()
        advanceUntilIdle()
        assertEquals("Timed out", h.state.value.shareHistory.error)

        val again = CompletableDeferred<FfiShareHistoryPage>()
        h.core.getShareHistoryHandler = { _, _, _ -> again.await() }
        h.controller.refreshShareHistory()
        assertTrue(h.state.value.shareHistory.isLoading)
        assertEquals("Timed out", h.state.value.shareHistory.error)

        h.controller.setShareHistoryDirection(FfiShareDirection.OUTGOING)
        assertNull(h.state.value.shareHistory.error)

        again.complete(FfiShareHistoryPage(entries = emptyList(), nextCursor = null))
        advanceUntilIdle()
        assertNull(h.state.value.shareHistory.error)
        assertFalse(h.state.value.shareHistory.isLoading)
    }

    @Test
    fun offlineOnlyIsNoFailureOfTheShareHistory() = runTest {
        val h = Harness(this)
        var asked = 0
        h.core.getShareHistoryHandler = { _, _, _ ->
            asked += 1
            throw FfiException.Http("Timed out")
        }
        h.controller.openShareHistory()
        advanceUntilIdle()
        assertEquals("Timed out", h.state.value.shareHistory.error)

        h.state.update { it.copy(config = it.config.copy(offlineOnly = true)) }
        h.controller.refreshShareHistory()
        advanceUntilIdle()
        assertNull(h.state.value.shareHistory.error)
        assertFalse(h.state.value.shareHistory.isLoading)
        assertTrue(h.state.value.shareHistory.offline)
        assertEquals(1, asked)

        h.state.update { it.copy(config = it.config.copy(offlineOnly = false)) }
        assertTrue("not an empty list before it loads", h.state.value.shareHistory.offline)
        h.controller.onReturnOnline()
        assertFalse(h.state.value.shareHistory.offline)
        assertTrue(h.state.value.shareHistory.isLoading)
        advanceUntilIdle()
        assertEquals("the open sheet loads again", 2, asked)

        h.controller.onEnterOfflineMode()
        assertTrue("from the moment the mode is on", h.state.value.shareHistory.offline)
    }

    @Test
    fun sharingAndTimingLoadTogetherAndOnlySupportedAccountsCanOptIn() = runTest {
        val h = Harness(this)
        h.controller.loadLibraryPreferences()
        advanceUntilIdle()
        h.controller.setLrclibWordTiming(true)
        advanceUntilIdle()
        assertTrue(h.core.timingWrites.isEmpty())
        assertNull(h.state.value.lrclibWordTiming)

        h.core.acceptSharesFlag = false
        h.core.wordTiming = false
        h.controller.loadLibraryPreferences()
        advanceUntilIdle()
        assertEquals(2, h.core.libraryReads)
        assertEquals(false, h.state.value.acceptShares)
        assertEquals(false, h.state.value.lrclibWordTiming)

        val saved = CompletableDeferred<Boolean>()
        h.core.saveTiming = { saved.await() }
        h.controller.setLrclibWordTiming(true)
        h.controller.setLrclibWordTiming(true)
        h.controller.loadLibraryPreferences()
        runCurrent()
        assertTrue(h.state.value.wordTimingSaving)
        assertEquals(false, h.state.value.lrclibWordTiming)
        assertEquals(listOf(true), h.core.timingWrites)
        assertEquals(2, h.core.libraryReads)
        h.core.wordTiming = true
        saved.complete(true)
        advanceUntilIdle()
        assertEquals("Changes reported while saving are read once", 3, h.core.libraryReads)
        assertEquals(true, h.state.value.lrclibWordTiming)
        assertFalse(h.state.value.wordTimingSaving)
        assertEquals(false, h.state.value.acceptShares)
    }

    @Test
    fun aLostReplyRequiresReadingTheAccountBeforeAnotherChoice() = runTest {
        val h = Harness(this)
        h.core.wordTiming = true
        h.controller.loadLibraryPreferences()
        advanceUntilIdle()
        h.core.saveTiming = {
            h.core.wordTiming = it
            error("reply lost")
        }
        h.controller.setLrclibWordTiming(false)
        advanceUntilIdle()
        assertNull(h.state.value.lrclibWordTiming)
        assertEquals(SettingNotSaved.Other, h.state.value.wordTimingProblem)
        h.controller.setLrclibWordTiming(false)
        h.controller.loadLibraryPreferences()
        advanceUntilIdle()
        assertEquals(2, h.core.libraryReads)
        assertEquals(listOf(false), h.core.timingWrites)
        assertNull(h.state.value.wordTimingProblem)
        assertEquals(false, h.state.value.lrclibWordTiming)
    }

    @Test
    fun goingOfflineOrChangingAccountsDropsPendingWordTiming() = runTest {
        val h = Harness(this, AppUiState(showSettingsSheet = true))
        h.core.wordTiming = false
        h.controller.loadLibraryPreferences()
        advanceUntilIdle()
        val saved = CompletableDeferred<Boolean>()
        h.core.saveTiming = { saved.await() }
        h.controller.setLrclibWordTiming(true)
        runCurrent()
        h.core.offlineOnlyFlag = true
        h.controller.onEnterOfflineMode()
        saved.complete(true)
        advanceUntilIdle()
        assertNull(h.state.value.lrclibWordTiming)
        assertFalse(h.state.value.wordTimingSaving)
        h.core.offlineOnlyFlag = false
        h.controller.onReturnOnline()
        advanceUntilIdle()
        assertEquals(false, h.state.value.lrclibWordTiming)
        val late = CompletableDeferred<Boolean>()
        h.core.saveTiming = { late.await() }
        h.controller.setLrclibWordTiming(true)
        runCurrent()
        h.controller.reset()
        h.core = FakeShareCoreClient()
        late.complete(true)
        advanceUntilIdle()
        assertNull(h.state.value.lrclibWordTiming)
        assertFalse(h.state.value.wordTimingSaving)
        h.controller.setLrclibWordTiming(true)
        advanceUntilIdle()
        assertTrue(h.core.timingWrites.isEmpty())
    }

    @Test
    fun loadLibraryPreferencesSurfacesErrorAndClearsOnRetrySuccess() = runTest {
        val h = Harness(this)
        h.core.getAcceptSharesHandler = {
            throw FfiException.ServerHttp(
                status = 503u,
                body = """{"message":"Upstream timeout"}""",
            )
        }

        h.controller.loadLibraryPreferences()
        advanceUntilIdle()

        assertNull(h.state.value.acceptShares)
        assertFalse(h.state.value.libraryPreferencesLoading)
        assertEquals("Upstream timeout", h.state.value.libraryPreferencesError)

        val retryGate = CompletableDeferred<Boolean>()
        h.core.getAcceptSharesHandler = { retryGate.await() }

        h.controller.loadLibraryPreferences()
        assertTrue(h.state.value.libraryPreferencesLoading)
        assertNull(h.state.value.libraryPreferencesError)

        retryGate.complete(false)
        advanceUntilIdle()

        assertEquals(false, h.state.value.acceptShares)
        assertFalse(h.state.value.libraryPreferencesLoading)
        assertNull(h.state.value.libraryPreferencesError)
    }

    @Test
    fun offlineToggleMidAcceptSharesSaveDiscardsOptimisticStateAndReloadsOnReconnect() = runTest {
        val h = Harness(
            this,
            initialState = AppUiState(
                config = PersistedAppConfig(username = "alice"),
                showSettingsSheet = true,
            ),
        )
        h.core.acceptSharesFlag = true

        h.controller.loadLibraryPreferences()
        advanceUntilIdle()
        assertEquals(true, h.state.value.acceptShares)

        val saveGate = CompletableDeferred<Boolean>()
        h.core.setAcceptSharesHandler = { saveGate.await() }

        h.controller.setAcceptShares(false)
        runCurrent()
        assertEquals(false, h.state.value.acceptShares)
        assertTrue(h.state.value.acceptSharesSaving)

        // Go offline mid-save: optimistic value must be discarded
        h.controller.onEnterOfflineMode()
        h.state.update { it.copy(config = it.config.copy(offlineOnly = true)) }
        h.core.offlineOnlyFlag = true

        assertNull(h.state.value.acceptShares)
        assertFalse(h.state.value.acceptSharesSaving)
        assertFalse(h.state.value.libraryPreferencesLoading)
        assertNull(h.state.value.libraryPreferencesError)

        // Stale save completing later does not overwrite state
        saveGate.complete(false)
        advanceUntilIdle()
        assertNull(h.state.value.acceptShares)

        // Return online while Settings sheet is open: reloads real server state
        h.state.update { it.copy(config = it.config.copy(offlineOnly = false)) }
        h.core.offlineOnlyFlag = false
        h.controller.onReturnOnline()
        advanceUntilIdle()

        assertEquals(true, h.state.value.acceptShares)
        assertFalse(h.state.value.libraryPreferencesLoading)
        assertNull(h.state.value.libraryPreferencesError)

        // Even when acceptShares was already loaded (not mid-save), reconnecting with Settings open reloads
        h.core.acceptSharesFlag = false
        h.controller.onEnterOfflineMode()
        h.state.update { it.copy(config = it.config.copy(offlineOnly = true)) }
        h.core.offlineOnlyFlag = true
        assertEquals(true, h.state.value.acceptShares)

        h.state.update { it.copy(config = it.config.copy(offlineOnly = false)) }
        h.core.offlineOnlyFlag = false
        h.controller.onReturnOnline()
        advanceUntilIdle()

        assertEquals(false, h.state.value.acceptShares)
    }

    @Test
    fun setAcceptSharesAppliesOptimisticUpdateAndRollsBackOnFailure() = runTest {
        val h = Harness(this)
        h.core.acceptSharesFlag = true

        // Initial load
        h.controller.loadLibraryPreferences()
        advanceUntilIdle()
        assertEquals(true, h.state.value.acceptShares)
        assertFalse(h.state.value.libraryPreferencesLoading)

        // Optimistic toggle to false with delayed server failure -> rolls back to true
        val gate = CompletableDeferred<Boolean>()
        var toggleCalls = 0
        h.core.setAcceptSharesHandler = { next ->
            toggleCalls++
            gate.await()
            next
        }

        h.controller.setAcceptShares(false)
        // Concurrent second toggle while saving is ignored
        h.controller.setAcceptShares(true)
        assertEquals(false, h.state.value.acceptShares)
        assertTrue(h.state.value.acceptSharesSaving)
        runCurrent()
        assertEquals(1, toggleCalls)

        gate.completeExceptionally(
            FfiException.ServerHttp(status = 500u, body = """{"message":"Database unavailable"}"""),
        )
        advanceUntilIdle()

        assertEquals(true, h.state.value.acceptShares)
        assertFalse(h.state.value.acceptSharesSaving)
        assertEquals("Database unavailable" to true, h.notices.last())

        // Successful toggle persists new state
        h.core.setAcceptSharesHandler = null
        h.controller.setAcceptShares(false)
        advanceUntilIdle()
        assertEquals(false, h.state.value.acceptShares)
        assertFalse(h.core.acceptSharesFlag)
        assertEquals("Incoming shares disabled" to false, h.notices.last())
    }

    @Test
    fun errorExtractionAndTimestampFormattingWorkCleanly() {
        assertEquals(
            "User has no library folder",
            extractServerJsonMessage("""{"code":400,"message":"User has no library folder"}"""),
        )
        assertEquals(
            """Escaped "quote" here""",
            extractServerJsonMessage("""{"message":"Escaped \"quote\" here"}"""),
        )
        assertEquals(
            "Server error (HTTP 502)",
            formatShareError(FfiException.ServerHttp(status = 502u, body = "{}")),
        )
        assertEquals(
            "Server error (HTTP 502)",
            formatShareError(
                FfiException.ServerHttp(
                    status = 502u,
                    body = "<html><head><title>502 Bad Gateway</title></head><body><h1>502 Bad Gateway</h1></body></html>",
                ),
            ),
        )
        assertEquals(
            "Server error (HTTP 502)",
            formatShareError(
                FfiException.ServerHttp(
                    status = 502u,
                    body = "<!DOCTYPE html><html><body>Bad Gateway</body></html>",
                ),
            ),
        )
        val longPlainText = "x".repeat(250)
        assertEquals(
            200,
            formatShareError(FfiException.ServerHttp(status = 500u, body = longPlainText)).length,
        )
        assertEquals(
            "May 1, 2026 · 14:30",
            formatShareTimestamp("2026-05-01T14:30:00Z", zoneId = ZoneOffset.UTC),
        )
        assertEquals(
            "Nov 28, 2026 · 20:15",
            formatShareTimestamp("2026-11-28T20:15:30.123456+00:00", zoneId = ZoneOffset.UTC),
        )
        assertEquals(
            "Nov 28, 2026 · 20:15",
            formatShareTimestamp("2026-11-28T22:15:30+02:00", zoneId = ZoneOffset.UTC),
        )
        assertEquals(
            "May 1, 2026 · 14:30",
            formatShareTimestamp("2026-05-01 14:30:00", zoneId = ZoneOffset.UTC),
        )

        val (completedText, completedTone) = formatShareScanStatus("completed")
        assertEquals(ShareScanStatusTone.SUCCESS, completedTone)
        assertTrue(completedText.contains("completed"))

        val (noAdminText, noAdminTone) = formatShareScanStatus("no_scan_account")
        assertEquals(ShareScanStatusTone.WARNING, noAdminTone)
        assertFalse(noAdminText.contains("no_scan_account"))

        val (timedOutText, timedOutTone) = formatShareScanStatus("timed_out")
        assertEquals(ShareScanStatusTone.WARNING, timedOutTone)
        assertTrue(timedOutText.contains("still running"))

        val (failedText, failedTone) = formatShareScanStatus("failed")
        assertEquals(ShareScanStatusTone.ERROR, failedTone)
        assertTrue(failedText.contains("manual scan"))

        val (unknownText, unknownTone) = formatShareScanStatus("queued")
        assertEquals(ShareScanStatusTone.NEUTRAL, unknownTone)
        assertEquals("Library scan status: queued", unknownText)

        assertEquals("hardlink (0 B)", formatShareLinkMode("hardlink"))
        assertEquals("reflink (0 B)", formatShareLinkMode("REFLINK"))
        assertEquals("copy", formatShareLinkMode("copy"))
    }

    @Test
    fun checkShareTargetBlocksSelectionAndSubmitWhenZeroShareableAndSurfacesPartialSkips() = runTest {
        val h = Harness(this)
        h.core.checkShareTargetHandler = { _, _ ->
            FfiShareTargetCheck(
                recipients = listOf(FfiShareRecipient("u-bob", "bob", null, null)),
                shareableTrackCount = 0u,
                unshareableTrackCount = 1u,
                blockedReason = "legacy_folder",
                blockedMessage = "This track is in a legacy shared folder and cannot be shared yet.",
            )
        }

        h.controller.openShareTrack(sampleTrack("legacy-1"))
        advanceUntilIdle()

        val blockedSheet = h.state.value.shareSheet
        assertNotNull(blockedSheet)
        assertEquals(0, blockedSheet!!.shareableTrackCount)
        assertEquals(1, blockedSheet.unshareableTrackCount)
        assertEquals("legacy_folder", blockedSheet.blockedReason)
        assertEquals(
            "This track is in a legacy shared folder and cannot be shared yet.",
            blockedSheet.blockedMessage,
        )

        // Selection and submission must be blocked when shareableTrackCount == 0
        h.controller.toggleShareRecipient("u-bob")
        h.controller.selectAllShareRecipients()
        assertTrue(h.state.value.shareSheet!!.selectedRecipientIds.isEmpty())
        h.controller.submitShare()
        advanceUntilIdle()
        assertTrue(h.core.shareRequests.isEmpty())

        // Partial album: 2 shareable, 1 unshareable -> allows selecting & sharing the rest
        h.core.checkShareTargetHandler = { _, _ ->
            FfiShareTargetCheck(
                recipients = listOf(FfiShareRecipient("u-bob", "bob", ownedTrackCount = 0u, totalTrackCount = 2u)),
                shareableTrackCount = 2u,
                unshareableTrackCount = 1u,
                blockedReason = "pending_discovery",
                blockedMessage = "Some tracks are still in Discovery and will be skipped.",
            )
        }
        h.controller.openShareAlbum(sampleAlbumDetail(albumId = "alb-partial"))
        advanceUntilIdle()

        val partialSheet = h.state.value.shareSheet!!
        assertEquals(2, partialSheet.shareableTrackCount)
        assertEquals(1, partialSheet.unshareableTrackCount)
        assertEquals("pending_discovery", partialSheet.blockedReason)

        h.controller.toggleShareRecipient("u-bob")
        assertEquals(setOf("u-bob"), h.state.value.shareSheet!!.selectedRecipientIds)
        h.controller.submitShare()
        advanceUntilIdle()
        assertEquals(1, h.core.shareRequests.size)
        assertEquals("alb-partial", h.core.shareRequests.single().albumId)
    }

    private class FakeShareCoreClient : CoreClient {
        var offlineOnlyFlag: Boolean = false
        val shareRecipients: MutableList<FfiShareRecipient> = mutableListOf()
        val shareHistoryEntries: MutableList<FfiShareHistoryEntry> = mutableListOf()
        val shareRequests: MutableList<FfiShareTracksRequest> = mutableListOf()
        val recipientQueries: MutableList<Pair<String?, String?>> = mutableListOf()
        var acceptSharesFlag: Boolean = true
        var listShareRecipientsHandler: (suspend (String?, String?) -> List<FfiShareRecipient>)? = null
        var checkShareTargetHandler: (suspend (String?, String?) -> FfiShareTargetCheck)? = null
        var shareTracksHandler: (suspend (FfiShareTracksRequest) -> FfiShareTracksResponse)? = null
        var getShareHistoryHandler: (suspend (FfiShareDirection, UInt?, UInt?) -> FfiShareHistoryPage)? = null
        var getAcceptSharesHandler: (suspend () -> Boolean)? = null
        var setAcceptSharesHandler: (suspend (Boolean) -> Boolean)? = null

        override fun isOfflineOnly(): Boolean = offlineOnlyFlag
        override fun setOfflineOnly(offlineOnly: Boolean) { offlineOnlyFlag = offlineOnly }

        override suspend fun listShareRecipients(
            songId: String?,
            albumId: String?,
        ): List<FfiShareRecipient> {
            recipientQueries.add(songId to albumId)
            return listShareRecipientsHandler?.invoke(songId, albumId) ?: shareRecipients.toList()
        }

        override suspend fun checkShareTarget(
            songId: String?,
            albumId: String?,
        ): FfiShareTargetCheck {
            recipientQueries.add(songId to albumId)
            checkShareTargetHandler?.let { return it(songId, albumId) }
            val recips = listShareRecipientsHandler?.invoke(songId, albumId) ?: shareRecipients.toList()
            val total = recips.firstOrNull()?.totalTrackCount ?: 1u
            return FfiShareTargetCheck(
                recipients = recips,
                shareableTrackCount = total,
                unshareableTrackCount = 0u,
                blockedReason = null,
                blockedMessage = null,
            )
        }

        override suspend fun shareTracks(request: FfiShareTracksRequest): FfiShareTracksResponse {
            shareRequests.add(request)
            shareTracksHandler?.let { return it(request) }
            val recipientNames = shareRecipients.associate { it.userId to it.username }
            val songIds = if (!request.albumId.isNullOrBlank()) listOf(request.albumId!!) else request.songIds
            val entries = songIds.flatMap { sid ->
                request.recipientUserIds.map { rid ->
                    FfiShareTrackEntry(
                        songId = sid,
                        title = "Track $sid",
                        artist = "Artist",
                        album = "Album",
                        recipientUserId = rid,
                        recipientUsername = recipientNames[rid] ?: rid,
                        status = "shared",
                        linkMode = "hardlink",
                        targetPath = null,
                        targetSongId = "$sid-$rid",
                        error = null,
                        warnings = emptyList(),
                    )
                }
            }
            return FfiShareTracksResponse(
                batchId = "batch-${shareRequests.size}",
                dryRun = request.dryRun,
                sharedCount = entries.size.toULong(),
                alreadyInLibraryCount = 0uL,
                failedCount = 0uL,
                scanStatus = "completed",
                entries = entries,
            )
        }

        override suspend fun getShareHistory(
            direction: FfiShareDirection,
            limit: UInt?,
            offset: UInt?,
        ): FfiShareHistoryPage {
            getShareHistoryHandler?.let { return it(direction, limit, offset) }
            return FfiShareHistoryPage(entries = shareHistoryEntries.toList(), nextCursor = null)
        }

        var libraryReads = 0
        var wordTiming: Boolean? = null
        val timingWrites = mutableListOf<Boolean>()
        var saveTiming: suspend (Boolean) -> Boolean = { it }
        override suspend fun getLibraryPreferences(): FfiLibraryPreferences {
            libraryReads++
            return FfiLibraryPreferences(getAcceptShares(), wordTiming)
        }

        override suspend fun setLrclibWordTiming(enabled: Boolean): Boolean {
            timingWrites += enabled
            return saveTiming(enabled)
        }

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

        override fun close() = Unit

        // --- Unused interface stubs ---
        override fun autoRootTabs(): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun autoChildren(parentId: String): List<FfiAutoBrowseNode> = emptyList()
        override suspend fun autoChildrenWithOffline(parentId: String, offlineOnly: Boolean): List<FfiAutoBrowseNode> = emptyList()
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
        override suspend fun coverArtLocalPath(coverArtId: String): String? = null
        override fun coverArtLocalPathSync(coverArtId: String): String? = null
        override suspend fun deadLetterOutbox(): List<FfiOutboxRow> = emptyList()
        override suspend fun takeRefusedDecisions(): List<FfiRefusedDecision> = emptyList()
        override suspend fun drainOutboxLast() = Unit
        override suspend fun deleteAlbumLocal(albumId: String): Boolean = false
        override suspend fun deletePlaylistLocal(playlistId: String): Boolean = false
        override suspend fun deleteTracksLocal(songIds: List<String>): ULong = 0uL
        override suspend fun clearTransferHistory(items: List<String>): UInt = 0u
        override suspend fun discardDownloads(item: String, scope: String): FfiDiscardReply =
            throw UnsupportedOperationException()
        override suspend fun dismissTransfers(items: List<String>): UInt = 0u
        override suspend fun jobDiagnosis(jobId: String): FfiDiagnosis = throw UnsupportedOperationException()
        override suspend fun previewDiscard(item: String): FfiDiscardReply = throw UnsupportedOperationException()
        override suspend fun disconnectTransfersWs() = Unit
        override suspend fun disconnectWs() = Unit
        override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch): String = throw UnsupportedOperationException()
        override suspend fun downloadTrack(trackId: String, profile: FfiAudioQualityProfile, pinned: Boolean, pinSource: String?): FfiDownloadOutcome = throw UnsupportedOperationException()
        override suspend fun classifyDiscovery(trackId: String): Boolean? = getTrack(trackId)?.isDiscovery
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
        override fun oneStarDeletion(): Boolean? = null
        override fun oneStarDeletionRead(): Boolean? = null
        override suspend fun refreshOneStarDeletion(): Boolean? = null
        override suspend fun setOneStarDeletion(on: Boolean) = Unit
        override suspend fun enqueueDiscoveryPlay(play: FfiDiscoveryPlay): Boolean = false
        override suspend fun drainDiscoveryPlays(): Long? = null
        override suspend fun drainOutbox(): FfiDrainReport = FfiDrainReport(0uL, 0uL, 0uL, null)
        override suspend fun enforceCacheBudget(): ULong = 0uL
        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long = 0L
        override suspend fun enqueueMutationWithKey(mutation: FfiOutboxMutation, idempotencyKey: String): Long = 0L
        override suspend fun fetchBootstrap(): FfiClientBootstrap? = null
        override fun getActiveLocale(): String = "en"
        override fun getLocalePreference(): String? = null
        override fun setActiveLocale(bcp47: String) = Unit
        override suspend fun setLocalePreference(locale: String?) = Unit
        override suspend fun fetchImportChoices(item: String): FfiMatchChoices =
            FfiMatchChoices(
                kind = FfiMatchKind.TRACK, candidates = emptyList(), missingTags = false, canSeparate = false,
                tags = FfiImportTags(artist = "", title = "", album = null, year = null), job = null,
            )
        override suspend fun getAlbum(albumId: String): FfiAlbum? = null
        override suspend fun getArtist(artistId: String): FfiArtist? = null
        override suspend fun getOrFetchCoverArt(coverArtId: String, size: UInt?): String = ""
        override suspend fun getRemoteAlbum(albumId: String, title: String): FfiRemoteAlbumDetail = throw UnsupportedOperationException()
        override suspend fun getRemoteArtist(artistId: String, name: String?, more: CatalogArtistListener): FfiRemoteArtistDetail = throw UnsupportedOperationException()
        override suspend fun getTrack(trackId: String): FfiTrack? = null
        override suspend fun getTracksByIds(ids: List<String>): List<FfiTrack> = emptyList()
        override suspend fun libraryStats(): FfiLibraryStats = throw UnsupportedOperationException()
        override suspend fun listAlbums(artistId: String?): List<FfiAlbum> = emptyList()
        override suspend fun listArtists(): List<FfiArtist> = emptyList()
        override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> = emptyList()
        override suspend fun listOfflineTracks(): List<FfiDownloadOutcome> = emptyList()
        override suspend fun listPinnedTargets(): List<FfiPinState> = emptyList()
        override suspend fun recordListen(listen: org.soulbeet.core.FfiListen) = Unit
        override suspend fun syncResumePoints() = Unit
        override suspend fun resumeTiles(): List<org.soulbeet.core.FfiResumeTile> = emptyList()
        override suspend fun listPlaylists(): List<FfiPlaylist> = emptyList()
        override suspend fun listStarredTracks(): List<FfiTrack> = emptyList()
        override suspend fun libraryInsights(): org.soulbeet.core.FfiLibraryInsights = throw UnsupportedOperationException()
        override suspend fun hasSynced(): Boolean = true
        override suspend fun hasMusicServer(): Boolean = true
        override suspend fun takeRefusedHearts(): List<org.soulbeet.core.RefusedHeart> = emptyList()
        override suspend fun takeRefusedDeletions(): List<org.soulbeet.core.RefusedDeletion> = emptyList()
        override suspend fun takeRefusedRatings(): List<org.soulbeet.core.RefusedRating> = emptyList()
        override suspend fun takeHeartOffWithUndo(songId: String) = Unit
        override suspend fun sendHeart(songId: String) = Unit
        override suspend fun isHeartAhead(songId: String): Boolean = false
        override suspend fun listTracks(query: String?, sort: FfiTrackSort, ascending: Boolean, offlineOnly: Boolean, starredOnly: Boolean, limit: UInt, offset: UInt): FfiTrackPage = FfiTrackPage(emptyList(), 0uL)
        override suspend fun listTracksByAlbum(albumId: String): List<FfiTrack> = emptyList()
        override suspend fun listTracksByPlaylist(playlistId: String): List<FfiTrack> = emptyList()
        override suspend fun loadPlaybackSession(): FfiPersistedPlaybackSession? = null
        override fun openSourcePick(
            target: FfiPickTarget,
            found: FfiPickFound?,
            listener: SourcePickListener,
        ): SourcePickHandle = throw UnsupportedOperationException()
        override suspend fun directSearchServices(): List<FfiDirectService> = emptyList()

        override suspend fun outboxSummary(): FfiOutboxSummary = FfiOutboxSummary(0uL, 0uL, null, null)
        override suspend fun pendingOutbox(): List<FfiOutboxRow> = emptyList()
        override suspend fun pin(target: FfiPinTarget): List<String> = emptyList()
        override suspend fun pendingManualPinTracks(target: FfiPinTarget): org.soulbeet.core.FfiPendingPin = org.soulbeet.core.FfiPendingPin(emptyList(), emptyList(), false)
        override suspend fun stopPinDownload(target: FfiPinTarget): Boolean = false
        override suspend fun nextPinRetryAt(): Long? = null
        override suspend fun prefetchQueue(queueTrackIds: List<String>, currentIndex: UInt, profile: FfiAudioQualityProfile, isWifi: Boolean): List<String> = emptyList()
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
        override suspend fun playbackSessionHeaders(url: String): List<FfiHttpHeader> = throw UnsupportedOperationException()
        override suspend fun resolvePlaybackSource(trackId: String, profile: FfiAudioQualityProfile): FfiPlaybackSource = throw UnsupportedOperationException()
        override suspend fun resolveStreamSource(trackId: String, profile: FfiAudioQualityProfile): FfiPlaybackSource = throw UnsupportedOperationException()
        override suspend fun resolvePlaybackSourceWithOffline(
            trackId: String,
            profile: FfiAudioQualityProfile,
            offlineOnly: Boolean,
        ): FfiPlaybackSource = throw UnsupportedOperationException()
        override suspend fun retryDeadLetters(): ULong = 0uL
        override suspend fun runAutoCacheRules(profile: FfiAudioQualityProfile, isWifi: Boolean): List<String> = emptyList()
        override suspend fun savePlaybackSession(session: FfiPersistedPlaybackSession) = Unit
        override suspend fun search(query: String, limit: UInt): FfiSearchResults = throw UnsupportedOperationException()
        override suspend fun searchLocal(query: String, limit: UInt): FfiSearchResults = throw UnsupportedOperationException()
        override suspend fun searchRemote(query: String, provider: String?, limit: UInt, more: CatalogSearchListener): FfiRemoteCatalogResults = throw UnsupportedOperationException()
        override suspend fun catalogCover(releaseMbid: String, releaseGroupMbid: String?): ByteArray? = null
        override suspend fun findClips(ask: FfiClipAsk): FfiClipAnswer = error("nobody has clips")
        override suspend fun setCachePolicy(policy: FfiCachePolicy) = Unit
        override fun setSharedAudioStorage(storage: org.soulbeet.core.SharedAudioStorage) = Unit
        override fun setEventListener(listener: CoreEventListener) = Unit
        override suspend fun setNavidromeCredentials(creds: FfiNavidromeCredentials) = Unit
        override suspend fun setSoulbeetAuth(auth: FfiSoulbeetAuth) = Unit
        override suspend fun renewSoulbeetAuth(expected: FfiSoulbeetAuth, renewed: FfiSoulbeetAuth) = true
        override fun setTransferListener(listener: TransferEventListener) = Unit
        override suspend fun getMixesValidUntilUnixMs(): Long? = null
        override fun setWeatherCoordinates(lat: Double?, lon: Double?) = Unit
        override suspend fun syncContextualMixesIfStale(force: Boolean): Boolean = false
        override suspend fun shutdown() = Unit
        override suspend fun syncNow(forceFull: Boolean): FfiSyncReport = throw UnsupportedOperationException()
        override suspend fun syncSongById(songId: String): FfiTrack? = null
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
        override suspend fun voiceSearch(query: String): FfiVoiceMatchResult? = null
        override suspend fun voiceSearchWithOffline(query: String, offlineOnly: Boolean): FfiVoiceMatchResult? = null
        override suspend fun warmCoverArtCache(maxItems: UInt, size: UInt?): UInt = 0u
        override suspend fun endlessNextWithOffline(req: FfiEndlessRequest, offlineOnly: Boolean): FfiEndlessResponse =
            endlessNext(req)
        override suspend fun endlessNext(req: FfiEndlessRequest): FfiEndlessResponse =
            FfiEndlessResponse(tracks = emptyList(), feel = req.feel ?: FfiEndlessFeel.BALANCED, usedSonic = false)
        override suspend fun startRadio(seedSongId: String?, seedArtist: String?, limit: UInt): List<FfiEndlessTrack> = emptyList()
        override suspend fun syncEndlessSettings(
            previous: FfiEndlessSettings,
            edit: FfiEndlessSettings?,
            replay: Boolean,
            useLocal: Boolean?,
        ): FfiEndlessState = FfiEndlessState(edit ?: previous, FfiEndlessSync.CURRENT)
        override suspend fun isSonicAvailable(): Boolean = false
        override suspend fun listNotifications(limit: UInt?, offset: UInt?, unreadOnly: Boolean?): FfiNotificationListPage =
            FfiNotificationListPage(items = emptyList(), unreadCount = 0uL, nextCursor = null, newestId = null)
        override suspend fun getUnreadNotificationCount(): ULong = 0uL
        override suspend fun markNotificationsRead(ids: List<String>, all: Boolean): ULong = 0uL
        override suspend fun markAllNotificationsRead(upTo: String?): ULong = 0uL
        override suspend fun dismissNotifications(ids: List<String>, all: Boolean): ULong = 0uL
        override suspend fun getShareBatch(batchId: String, recipientUserId: String?): FfiShareBatchDetail =
            throw UnsupportedOperationException()
    }
}
