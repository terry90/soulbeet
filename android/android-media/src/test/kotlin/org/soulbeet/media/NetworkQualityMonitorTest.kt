package org.soulbeet.media

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiCachePolicy

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NetworkQualityMonitorTest {

    @Test
    fun meteringDowngradeCancelsOnlyTheCurrentPrefetch() = runTest {
        val monitor = NetworkQualityMonitor(RuntimeEnvironment.getApplication())
        monitor.updateUnmetered(true)
        val started = CompletableDeferred<Boolean>()
        var cancelled = false
        val parent = launch {
            monitor.prefetch { unmetered ->
                started.complete(unmetered)
                try {
                    awaitCancellation()
                } finally {
                    cancelled = true
                }
            }
        }
        assertTrue(started.await())
        monitor.updateUnmetered(false)
        parent.join()
        assertTrue(cancelled)
        assertFalse(parent.isCancelled)
        monitor.prefetch { assertFalse(it) }
        monitor.updateUnmetered(true)
        monitor.prefetch { assertTrue(it) }
    }

    @Test
    fun automaticDownloadsRespectCurrentRulesAndMeteredWifi() {
        val disabled = FfiCachePolicy(
            maxBytes = 1024uL,
            coverArtMaxBytes = 1024uL,
            wifiOnlyAutoCache = true,
            prefetchQueueCount = 0u,
            autoPinStarred = false,
            autoPinWeeklyRadar = false,
            autoPinActiveSeasonal = false,
            autoPinDriveMix = false,
        )
        assertFalse(OfflineSyncWorker.canAutoDownload(disabled, true))
        for (enabled in listOf(
            disabled.copy(autoPinDriveMix = true),
            disabled.copy(autoPinStarred = true),
            disabled.copy(autoPinWeeklyRadar = true),
            disabled.copy(autoPinActiveSeasonal = true),
        )) {
            assertFalse(OfflineSyncWorker.canAutoDownload(enabled, false))
            assertTrue(OfflineSyncWorker.canAutoDownload(enabled, true))
            assertTrue(OfflineSyncWorker.canAutoDownload(enabled.copy(wifiOnlyAutoCache = false), false))
        }
    }

    @Test
    fun resolveEffectiveAudioQualityHonorsAutoAndExplicitProfiles() {
        assertEquals(
            FfiAudioQualityProfile.LosslessFlac,
            resolveEffectiveAudioQuality(OfflineSyncWorker.PROFILE_AUTO, isUnmetered = true),
        )
        assertEquals(
            FfiAudioQualityProfile.CellularOpus160,
            resolveEffectiveAudioQuality(OfflineSyncWorker.PROFILE_AUTO, isUnmetered = false),
        )
        assertEquals(
            FfiAudioQualityProfile.LosslessFlac,
            resolveEffectiveAudioQuality(OfflineSyncWorker.PROFILE_LOSSLESS_FLAC, isUnmetered = false),
        )
        assertEquals(
            FfiAudioQualityProfile.CellularOpus160,
            resolveEffectiveAudioQuality(OfflineSyncWorker.PROFILE_CELLULAR_OPUS_160, isUnmetered = true),
        )
        // Null/blank defaults to Smart Auto
        assertEquals(
            FfiAudioQualityProfile.LosslessFlac,
            resolveEffectiveAudioQuality(null, isUnmetered = true),
        )
        assertEquals(
            FfiAudioQualityProfile.CellularOpus160,
            resolveEffectiveAudioQuality("", isUnmetered = false),
        )
    }

    @Test
    fun monitorUpdateUnmeteredEmitsChangesAndStopsCleanly() {
        val context = RuntimeEnvironment.getApplication()
        val observed = mutableListOf<Boolean>()
        val monitor = NetworkQualityMonitor(context) { observed.add(it) }
        monitor.start()

        val initial = monitor.isUnmetered.value
        monitor.updateUnmetered(!initial)
        assertEquals(!initial, monitor.isUnmetered.value)
        assertEquals(listOf(!initial), observed)

        // Duplicate update does not re-emit
        monitor.updateUnmetered(!initial)
        assertEquals(1, observed.size)

        monitor.updateUnmetered(initial)
        assertEquals(listOf(!initial, initial), observed)

        monitor.stop()
        // Calling stop twice is idempotent and safe
        monitor.stop()
    }

    @Test
    fun repositoryTracksQualityProfileKeyAndNetworkTransitions() {
        val repo = SoulbeetMediaRepository()
        assertEquals(OfflineSyncWorker.PROFILE_AUTO, repo.playbackState.value.qualityProfileKey)
        assertTrue(repo.playbackState.value.isUnmeteredNetwork)
        assertEquals(FfiAudioQualityProfile.LosslessFlac, repo.playbackState.value.audioQualityProfile)

        repo.setIsUnmeteredNetwork(false)
        assertFalse(repo.playbackState.value.isUnmeteredNetwork)
        assertEquals(FfiAudioQualityProfile.CellularOpus160, repo.playbackState.value.audioQualityProfile)

        repo.setQualityProfileKey(OfflineSyncWorker.PROFILE_LOSSLESS_FLAC)
        assertEquals(FfiAudioQualityProfile.LosslessFlac, repo.playbackState.value.audioQualityProfile)

        repo.setQualityProfileKey(OfflineSyncWorker.PROFILE_AUTO)
        assertEquals(FfiAudioQualityProfile.CellularOpus160, repo.playbackState.value.audioQualityProfile)
    }
}
