package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.core.FfiCachePolicy
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiException
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class DownloadPolicyViewModelTest {
    @Test
    fun cleanupReselectionAndRefusedReductionsKeepThePreviousLimit() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        SoulbeetCoreProvider.clear()
        try {
            val app = ApplicationProvider.getApplicationContext<Application>()
            val model = MainViewModel(app)
            model.ioDispatcher = dispatcher
            model.uiState.first { !it.isBooting }
            val saved = AppPreferencesStore(app).getSnapshot().cacheMaxAudioBytes
            val policy = FfiCachePolicy(4096uL, 1024uL, true, 0u, true, false, false, true)
            var cleared = 0
            val changes = mutableListOf<FfiCachePolicy>()
            val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
                override suspend fun cachePolicy() = policy
                override suspend fun cacheStats() = FfiCacheStats(3072uL, 3072uL, 0uL, 1uL, 1uL, 0uL, 0uL, 4096uL)

                override suspend fun setCachePolicy(policy: FfiCachePolicy) {
                    changes.add(policy)
                    if (policy.maxBytes < 3072uL) throw FfiException.AudioStorageFull()
                }

                override suspend fun clearUnpinnedCache(): ULong {
                    cleared++
                    return 2uL
                }
            }
            model.coreClientProvider = { core }
            model.setCacheMaxAudioBytes(4096L)
            model.setAutoPinWeeklyRadar(false)
            model.clearUnpinnedCache()
            advanceUntilIdle()
            assertEquals(1, cleared)
            assertEquals(emptyList<FfiCachePolicy>(), changes)
            model.setCacheMaxAudioBytes(2048L)
            advanceUntilIdle()
            assertEquals(listOf(policy.copy(maxBytes = 2048uL)), changes)
            assertNotNull(model.uiState.value.downloadSettingsError)
            assertEquals(saved, AppPreferencesStore(app).getSnapshot().cacheMaxAudioBytes)
        } finally {
            SoulbeetCoreProvider.clear()
            Dispatchers.resetMain()
        }
    }
}
