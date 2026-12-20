package org.soulbeet.media

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiSyncReport

class ManualPinDownloadsTest {
    @After
    fun tearDown() = ManualPinDownloads.clear()

    private open class SavedPlaylist(size: Int) : FakeCoreClient() {
        val target = FfiPinTarget.Playlist("road-trip")
        val missing = (1..size).map { "song-$it" }.toMutableSet()
        val downloaded = mutableListOf<String>()
        var active = true
        var pinnedAt = 42L
        var beforeDownload: (String) -> Unit = {}

        override suspend fun listPinnedTargets(): List<FfiPinState> =
            if (active) listOf(FfiPinState(target, pinnedAt)) else emptyList()

        override suspend fun pendingManualPinTracks(target: FfiPinTarget): List<String> =
            if (active && target == this.target) missing.toList() else emptyList()

        override suspend fun pin(target: FfiPinTarget): List<String> = error("Must not re-pin a collection")

        override suspend fun downloadTrack(
            trackId: String,
            profile: FfiAudioQualityProfile,
            pinned: Boolean,
            pinSource: String?,
        ): FfiDownloadOutcome {
            assertFalse(pinned)
            assertFalse(isOfflineOnly())
            beforeDownload(trackId)
            assertTrue(missing.remove(trackId))
            downloaded.add(trackId)
            return FfiDownloadOutcome(
                trackId, "/cache/$trackId", "flac", null, 100uL, true, pinSource, 0L, 0L,
            )
        }

        suspend fun reconcile(): Boolean =
            ManualPinDownloads.reconcile(this, canRetry = true) { FfiAudioQualityProfile.LosslessFlac }
    }

    @Test
    fun lostFolderNeverCompletesAPinUntilReadableAgain() = runTest {
        val core = object : SavedPlaylist(1) {
            var revoked = false
            override suspend fun pendingManualPinTracks(target: FfiPinTarget): List<String> {
                if (revoked) throw FfiException.Offline("Save folder unavailable")
                return super.pendingManualPinTracks(target)
            }
        }
        core.beforeDownload = { core.revoked = true }
        assertFalse(core.reconcile())
        assertEquals(PinDownloadPhase.INCOMPLETE, ManualPinDownloads.progress.value[core.target]?.phase)
        ManualPinDownloads.clear()
        assertFalse(ManualPinDownloads.restore(core))
        assertEquals(PinDownloadPhase.INCOMPLETE, ManualPinDownloads.progress.value[core.target]?.phase)
        assertFalse(core.reconcile())
        assertEquals(listOf("song-1"), core.downloaded)
        core.revoked = false
        assertFalse(ManualPinDownloads.restore(core))
        assertNull(ManualPinDownloads.progress.value[core.target])
    }

    @Test
    fun allManualSongsDownloadWithAutomaticCollectionsDisabled() = runTest {
        for (size in listOf(26, 51)) {
            val core = SavedPlaylist(size)
            assertFalse(core.reconcile())
            assertEquals(size, core.downloaded.distinct().size)
            assertTrue(core.missing.isEmpty())
            assertNull(ManualPinDownloads.progress.value[core.target])
        }
    }

    @Test
    fun syncingASavedPlaylistQueuesItsNewSongsAfterSyncFinishes() = runTest {
        val core = object : SavedPlaylist(0) {
            override suspend fun syncNow(forceFull: Boolean): FfiSyncReport {
                missing.add(if (forceFull) "second" else "first")
                return FfiSyncReport(forceFull, 0uL, 0uL, 1uL, 1uL, 0uL, 0uL, emptyList())
            }
        }
        val pending = mutableListOf<String>()
        for (full in listOf(false, true)) {
            val report = SoulbeetWorkScheduler.syncAndSchedulePins(core, full) {
                pending.addAll(core.missing)
            }
            assertEquals(full, report.fullSync)
            assertFalse(core.reconcile())
        }
        assertEquals(listOf("first", "second"), pending)
        assertEquals(pending, core.downloaded)
        core.active = false
        SoulbeetWorkScheduler.syncAndSchedulePins(core, false) { error("Pin was removed") }
    }

    @Test
    fun offlineAndInterruptedPinsResumeFromFilesWithoutDuplicatingSongs() = runTest {
        val core = SavedPlaylist(51)
        core.offlineOnlyFlag = true
        assertTrue(ManualPinDownloads.restore(core))
        assertFalse(core.reconcile())
        assertTrue(core.downloaded.isEmpty())
        assertEquals(PinDownloadPhase.QUEUED, ManualPinDownloads.progress.value[core.target]?.phase)

        core.offlineOnlyFlag = false
        core.beforeDownload = { if (it == "song-26") throw CancellationException() }
        val interruption = runCatching { core.reconcile() }.exceptionOrNull()
        assertTrue(interruption is CancellationException)
        assertTrue(core.downloaded.size in 24..26)

        ManualPinDownloads.clear()
        core.beforeDownload = {}
        assertTrue(ManualPinDownloads.restore(core))
        assertFalse(core.reconcile())
        assertEquals(51, core.downloaded.size)
        assertEquals(51, core.downloaded.distinct().size)
        assertFalse(ManualPinDownloads.restore(core))
    }

    @Test
    fun unpinDuringTransferStopsAtTheCurrentBatch() = runTest {
        val core = SavedPlaylist(51)
        core.beforeDownload = { core.active = false }
        assertFalse(core.reconcile())
        assertTrue(core.downloaded.size in 1..3)
        assertNull(ManualPinDownloads.progress.value[core.target])
        assertFalse(core.reconcile())
        assertTrue(core.downloaded.size <= 3)
    }

    @Test
    fun storageLimitPausesAfterCurrentBatchAndResumesWithoutRepeatingSavedTracks() = runTest {
        val core = SavedPlaylist(51)
        var attempts = 0
        core.beforeDownload = {
            attempts++
            if (it == "song-2") throw FfiException.AudioStorageFull()
            if (it == "song-3") throw FfiException.Http("busy")
        }
        assertFalse(core.reconcile())
        assertEquals(3, attempts)
        assertEquals(listOf("song-1"), core.downloaded)
        val paused = ManualPinDownloads.progress.value.getValue(core.target)
        assertEquals(PinDownloadPhase.INCOMPLETE, paused.phase)
        assertTrue(paused.storageLimitReached)
        assertTrue(ManualPinDownloads.pausedForStorage)
        assertEquals(1, paused.completed)
        core.beforeDownload = {}
        assertFalse(core.reconcile())
        assertFalse(ManualPinDownloads.pausedForStorage)
        assertEquals(51, core.downloaded.distinct().size)
        assertNull(ManualPinDownloads.progress.value[core.target])
    }

    @Test
    fun failedSongNeverCountsAsDownloadedOrBlocksTheRemainingCollection() = runTest {
        val core = SavedPlaylist(26)
        core.beforeDownload = { if (it == "song-1") throw FfiException.ServerHttp(503u, "busy") }
        assertTrue(core.reconcile())
        assertEquals(25, core.downloaded.size)
        assertEquals(PinDownloadPhase.QUEUED, ManualPinDownloads.progress.value[core.target]?.phase)
        core.beforeDownload = { throw FfiException.ServerHttp(404u, "missing") }
        assertFalse(core.reconcile())
        assertEquals(PinDownloadPhase.INCOMPLETE, ManualPinDownloads.progress.value[core.target]?.phase)
        core.beforeDownload = {}
        assertFalse(core.reconcile())
        assertEquals(26, core.downloaded.size)
        assertNull(ManualPinDownloads.progress.value[core.target])
    }

    @Test
    fun successfulDrainWithRetryDeadlineSchedulesAnotherAttemptButDeadLettersDoNot() = runTest {
        val deadlines = mutableListOf<Long>()
        val reports = listOf(
            FfiDrainReport(0uL, 1uL, 2uL, 120L),
            FfiDrainReport(2uL, 0uL, 0uL, null),
            FfiDrainReport(0uL, 1uL, 0uL, null),
        ).iterator()
        val core = object : FakeCoreClient() {
            override suspend fun drainOutbox(): FfiDrainReport = reports.next()
        }
        repeat(3) { SoulbeetWorkScheduler.drainAndSchedule(core) { deadlines.add(it) } }
        assertEquals(listOf(120L), deadlines)
    }

    @Test
    fun repinningTargetWithNewTimestampDuringTransferDoesNotAbortDownload() = runTest {
        val core = SavedPlaylist(9)
        core.beforeDownload = { trackId ->
            if (trackId == "song-1") {
                core.pinnedAt = 999L
            }
        }
        assertFalse(core.reconcile())
        assertEquals(9, core.downloaded.distinct().size)
        assertTrue(core.missing.isEmpty())
        assertNull(ManualPinDownloads.progress.value[core.target])
    }

    @Test
    fun restoreTransitionsIncompletePinBackToQueuedWhenFolderRecoversWithMissingTracks() = runTest {
        val core = object : SavedPlaylist(3) {
            var revoked = true
            override suspend fun pendingManualPinTracks(target: FfiPinTarget): List<String> {
                if (revoked) throw FfiException.Offline("Save folder unavailable")
                return super.pendingManualPinTracks(target)
            }
        }
        assertFalse(ManualPinDownloads.restore(core))
        assertEquals(PinDownloadPhase.INCOMPLETE, ManualPinDownloads.progress.value[core.target]?.phase)

        core.revoked = false
        assertTrue(ManualPinDownloads.restore(core))
        val restored = ManualPinDownloads.progress.value[core.target]
        assertEquals(PinDownloadPhase.QUEUED, restored?.phase)
        assertEquals(3, restored?.total)
        assertEquals(0, restored?.completed)
    }
}
