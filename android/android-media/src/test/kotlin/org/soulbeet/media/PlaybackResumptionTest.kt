package org.soulbeet.media

import androidx.media3.common.C
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiPersistedPlaybackSession
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PlaybackResumptionTest {

    private val authority = "org.soulbeet.app.art"

    @get:Rule val folder = TemporaryFolder()

    private fun FakeCoreClient.cache(id: String): File {
        val file = folder.newFile().apply { writeBytes(byteArrayOf(1, 2, 3)) }
        offlineTracks.add(
            FfiDownloadOutcome(
                trackId = id,
                localPath = file.absolutePath,
                format = "flac",
                bitRate = 900u,
                sizeBytes = file.length().toULong(),
                pinned = true,
                pinSource = "test",
                downloadedAt = 100L,
                lastAccessedAt = 100L,
            ),
        )
        return file
    }

    @Test
    fun resumeAndTransferPreserveOnlyTheActiveOccurrence() = runTest {
        val core = FakeCoreClient()
        val ids = listOf("a", "b", "a")
        ids.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        val play = FfiActiveDiscoveryPlay(
            "play", "a", "row", 100L, "https://music.test", "user", 2L, true, 60_000uL, false,
        )
        PlaybackSessionStore.enqueueSave(core, SessionSnapshot(ids, 2, 95_000L, true, "Mix", activePlay = play))
        val restored = requireNotNull(PlaybackSessionStore.restoreSession(core, authority))
        assertEquals(2, restored.startIndex)
        assertEquals(play, restored.continuation?.activePlay)
        val transfer = PlaybackContinuation(play).attachTo(restored.items.last())
        assertEquals(play, PlaybackContinuation.from(transfer)?.activePlay)
        assertNull(PlaybackContinuation.from(restored.items.first()))
        core.cache("b")
        val fallback = requireNotNull(PlaybackSessionStore.restoreSession(core, authority, offlineOnly = true))
        assertNull(fallback.continuation)
    }

    @Test
    fun offlineRecentSelectsRealFilesAndNeverAppliesAnotherSongsPosition() = runTest {
        val core = FakeCoreClient()
        val ids = listOf("a", "b")
        ids.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        val cached = core.cache("a")
        PlaybackSessionStore.enqueueSave(core, SessionSnapshot(ids, 1, 42_000L, false, "Drive Mix"))

        suspend fun recent() = AutoBrowseTree.loadChildren(
            core = core,
            parentId = AutoBrowseTree.RECENT_ROOT_ID,
            page = 0,
            pageSize = 1,
            artAuthority = authority,
            offlineOnly = true,
        )
        val card = recent().single()
        assertEquals("a", AutoBrowseTree.resolveTrackId(card))
        val selected = MediaLibraryResolver.resolveSetMediaItems(
            core = core,
            requestedItems = listOf(card),
            startIndex = C.INDEX_UNSET,
            startPositionMs = C.TIME_UNSET,
            artAuthority = authority,
        )
        assertTrue(selected.isResumption)
        assertEquals(0L, selected.startPositionMs)
        val uri = requireNotNull(selected.items.single().localConfiguration?.uri)
        assertEquals("1", uri.getQueryParameter(SoulbeetDataSourceFactory.PARAM_OFFLINE))
        core.offlineOnlyFlag = true
        val restored = requireNotNull(PlaybackSessionStore.restoreSession(core, authority))
        assertEquals(listOf("a"), restored.items.map { it.mediaId })
        assertEquals(0, restored.startIndex)
        assertEquals(0L, restored.startPositionMs)

        cached.writeBytes(byteArrayOf(1))
        assertTrue(recent().isEmpty())
        cached.writeBytes(byteArrayOf())
        assertTrue(recent().isEmpty())
        assertTrue(cached.delete())
        assertNull(PlaybackSessionStore.restoreSession(core, authority))
        core.offlineOnlyFlag = false
        val online = requireNotNull(PlaybackSessionStore.restoreSession(core, authority))
        assertEquals(1, online.startIndex)
        assertEquals(42_000L, online.startPositionMs)
    }

    @Test
    fun missingCurrentTrackPrefersTheNextShuffledOccurrenceAndRemapsGeneratedItems() = runTest {
        val core = FakeCoreClient()
        val ids = listOf("a", "b", "c", "a")
        ids.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        core.cache("a")
        core.cache("b")
        PlaybackSessionStore.enqueueSave(
            core,
            SessionSnapshot(ids, 2, 42_000L, false, "Drive Mix", listOf(2, 1, 0, 3), listOf(3)),
        )
        val restored = requireNotNull(PlaybackSessionStore.restoreSession(core, authority, offlineOnly = true))
        assertEquals(listOf("a", "b", "a"), restored.items.map { it.mediaId })
        assertEquals(listOf(1, 0, 2), restored.shuffleOrder)
        assertEquals(1, restored.startIndex)
        assertEquals(0L, restored.startPositionMs)
        assertFalse(AutoBrowseTree.isEndlessFromExtras(restored.items[0].mediaMetadata.extras))
        assertTrue(AutoBrowseTree.isEndlessFromExtras(restored.items[2].mediaMetadata.extras))
    }

    @Test
    fun invalidSavedPermutationKeepsTheLinearQueueAndActiveOccurrence() = runTest {
        val core = FakeCoreClient()
        val ids = listOf("a", "b", "a")
        ids.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        PlaybackSessionStore.enqueueSave(
            core,
            SessionSnapshot(ids, 2, 8_000L, false, null, listOf(1, 0, 1), listOf(0)),
        )
        val restored = requireNotNull(PlaybackSessionStore.restoreSession(core, authority))
        assertTrue(restored.shuffleOrder.isEmpty())
        assertEquals(ids, restored.items.map { it.mediaId })
        assertEquals(2, restored.startIndex)
        assertEquals(8_000L, restored.startPositionMs)
        assertFalse(AutoBrowseTree.isEndlessFromExtras(restored.items[2].mediaMetadata.extras))
    }

    @Test
    fun clearWaitsForEarlierSavesAndIsVisibleBeforeResumption() = runTest {
        val started = CompletableDeferred<Unit>()
        val resume = CompletableDeferred<Unit>()
        val core = object : FakeCoreClient() {
            override suspend fun savePlaybackSession(session: FfiPersistedPlaybackSession) {
                if (session.queueTrackIds.isNotEmpty()) {
                    started.complete(Unit)
                    resume.await()
                }
                super.savePlaybackSession(session)
            }
        }
        core.tracksById["a"] = FakeCoreClient.sampleTrack("a")
        PlaybackSessionStore.enqueueSave(core, SessionSnapshot(listOf("a"), 0, 12_000L, true, "Mix"))
        started.await()
        val clear = PlaybackSessionStore.enqueueSave(core, SessionSnapshot.CLEARED)
        assertFalse(clear.isCompleted)
        resume.complete(Unit)
        assertNull(PlaybackSessionStore.restoreSession(core, authority))
        assertTrue(requireNotNull(core.persistedSession).queueTrackIds.isEmpty())
    }

    @Test
    fun restoreSessionPreservesExactPersistedQueueOrderAndPosition() = runTest {
        val core = FakeCoreClient()
        // Simulate DB returning tracks in arbitrary order; restoreSession MUST preserve queue order.
        core.returnTracksOutOfOrder = true
        core.tracksById["t1"] = FakeCoreClient.sampleTrack("t1", durationSecs = 180L)
        core.tracksById["t2"] = FakeCoreClient.sampleTrack("t2", durationSecs = 210L)
        core.tracksById["t3"] = FakeCoreClient.sampleTrack("t3", durationSecs = 240L)
        core.persistedSession = FfiPersistedPlaybackSession(
            queueTrackIds = listOf("t1", "t2", "t3"),
            currentIndex = 1u,
            positionMs = 45_000uL,
            isPlaying = true,
            sourceLabel = "Drive Mix",
            updatedAt = 1_700_000_000L,
        )

        val restored = PlaybackSessionStore.restoreSession(core, authority)

        assertNotNull(restored)
        assertEquals(listOf("t1", "t2", "t3"), restored!!.items.map { it.mediaId })
        assertEquals(1, restored.startIndex)
        assertEquals(45_000L, restored.startPositionMs)
        assertEquals("Drive Mix", restored.sourceLabel)
        assertEquals(
            "soulbeet://track/t2",
            restored.items[1].localConfiguration?.uri?.toString(),
        )
    }

    @Test
    fun restoreSessionClampsOutOfRangeIndexAndPosition() = runTest {
        val core = FakeCoreClient()
        core.tracksById["t1"] = FakeCoreClient.sampleTrack("t1", durationSecs = 120L)
        core.tracksById["t2"] = FakeCoreClient.sampleTrack("t2", durationSecs = 150L)
        core.persistedSession = FfiPersistedPlaybackSession(
            queueTrackIds = listOf("t1", "t2"),
            currentIndex = 99u,
            positionMs = 999_999uL,
            isPlaying = false,
            sourceLabel = null,
            updatedAt = 1_700_000_000L,
        )

        val restored = PlaybackSessionStore.restoreSession(core, authority)

        assertNotNull(restored)
        assertEquals(1, restored!!.startIndex)
        assertEquals(150_000L, restored.startPositionMs)
    }

    @Test
    fun restoreSessionRemapsIndexWhenEarlierTracksWereDeleted() = runTest {
        val core = FakeCoreClient()
        // t1 was deleted from library; t2 and t3 remain
        core.tracksById["t2"] = FakeCoreClient.sampleTrack("t2", durationSecs = 180L)
        core.tracksById["t3"] = FakeCoreClient.sampleTrack("t3", durationSecs = 200L)
        core.persistedSession = FfiPersistedPlaybackSession(
            queueTrackIds = listOf("t1", "t2", "t3"),
            currentIndex = 2u, // pointed at t3
            positionMs = 30_000uL,
            isPlaying = true,
            sourceLabel = "Weekly Radar",
            updatedAt = 1_700_000_000L,
        )

        val restored = PlaybackSessionStore.restoreSession(core, authority)

        assertNotNull(restored)
        assertEquals(listOf("t2", "t3"), restored!!.items.map { it.mediaId })
        assertEquals(1, restored.startIndex)
        assertEquals(30_000L, restored.startPositionMs)
    }

    @Test
    fun restoreSessionReturnsNullWhenEmptyOrAllTracksMissing() = runTest {
        val core = FakeCoreClient()
        assertNull(PlaybackSessionStore.restoreSession(core, authority))

        core.persistedSession = FfiPersistedPlaybackSession(
            queueTrackIds = listOf("deleted-1", "deleted-2"),
            currentIndex = 0u,
            positionMs = 10_000uL,
            isPlaying = false,
            sourceLabel = null,
            updatedAt = 1_700_000_000L,
        )
        assertNull(PlaybackSessionStore.restoreSession(core, authority))
    }

    @Test
    fun saveSessionClampsNegativeIndexAndPosition() = runTest {
        val core = FakeCoreClient()

        PlaybackSessionStore.saveSession(
            core = core,
            queueTrackIds = listOf("a", "b"),
            currentIndex = -5,
            positionMs = -100L,
            isPlaying = true,
            sourceLabel = "Starred",
            nowUnixSec = 1_700_005_000L,
        )

        val saved = core.persistedSession
        assertNotNull(saved)
        assertEquals(0u, saved!!.currentIndex)
        assertEquals(0uL, saved.positionMs)
        assertEquals(listOf("a", "b"), saved.queueTrackIds)
        assertEquals("Starred", saved.sourceLabel)
    }
}
