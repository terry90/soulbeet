package org.soulbeet.media

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAudioQualityProfile

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NetworkQualityMonitorTest {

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
