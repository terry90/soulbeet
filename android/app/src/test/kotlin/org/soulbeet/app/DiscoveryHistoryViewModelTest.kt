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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class DiscoveryHistoryViewModelTest {
    @Test
    fun unsupportedOfflineAndLostSaveResponseNeverRepeatOrInventPermission() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        SoulbeetCoreProvider.clear()
        try {
            val model = MainViewModel(ApplicationProvider.getApplicationContext())
            model.ioDispatcher = dispatcher
            model.uiState.first { !it.isBooting }
            advanceUntilIdle()
            val initial = FfiDiscoveryHistory("https://music.test", "alice", "device", false, 1L)
            var policy: FfiDiscoveryHistory? = null
            var writes = 0
            var reads = 0
            var remoteUpdate = false
            val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
                override suspend fun discoveryHistory() = policy
                override suspend fun refreshDiscoveryHistory(): FfiDiscoveryHistory? {
                    reads++
                    if (remoteUpdate) policy = initial.copy(enabled = true, generation = 4L)
                    return policy
                }
                override suspend fun setDiscoveryHistory(
                    expected: FfiDiscoveryHistory,
                    enabled: Boolean,
                ): FfiDiscoveryHistory {
                    writes++
                    assertEquals(policy, expected)
                    val saved = expected.copy(enabled = enabled, generation = expected.generation + 1L)
                    policy = saved
                    if (writes == 1) error("Lost reply")
                    return saved
                }
            }
            model.coreClientProvider = { core }
            model.updateUiStateForTest {
                it.copy(config = it.config.copy(
                    serverUrl = initial.server,
                    authKind = StoredAuthKind.BEARER,
                    authToken = "test",
                ))
            }
            model.refreshDiscoveryHistory()
            advanceUntilIdle()
            assertFalse(model.discoveryHistory.value.supported)
            model.setDiscoveryHistory(true)
            assertEquals(0, writes)

            policy = initial
            model.refreshDiscoveryHistory()
            advanceUntilIdle()
            assertTrue(model.discoveryHistory.value.supported)
            assertFalse(model.discoveryHistory.value.enabled)
            model.setDiscoveryHistory(true)
            model.setDiscoveryHistory(true)
            assertTrue(model.discoveryHistory.value.saving)
            advanceUntilIdle()
            assertTrue(model.discoveryHistory.value.failed)
            assertTrue(model.discoveryHistory.value.enabled)
            assertEquals(1, writes)
            assertEquals(3, reads)

            model.updateUiStateForTest { it.copy(config = it.config.copy(offlineOnly = true)) }
            model.refreshDiscoveryHistory()
            advanceUntilIdle()
            assertTrue(model.discoveryHistory.value.enabled)
            assertFalse(model.discoveryHistory.value.failed)
            model.setDiscoveryHistory(false)
            advanceUntilIdle()
            assertEquals(3, reads)
            assertEquals(1, writes)

            model.updateUiStateForTest { it.copy(config = it.config.copy(offlineOnly = false)) }
            model.setDiscoveryHistory(false)
            remoteUpdate = true
            model.refreshDiscoveryHistory()
            model.refreshDiscoveryHistory()
            advanceUntilIdle()
            assertTrue(model.discoveryHistory.value.enabled)
            assertEquals(4L, model.discoveryHistory.value.policy?.generation)
            assertEquals(4, reads)
            assertEquals(2, writes)
        } finally {
            SoulbeetCoreProvider.clear()
            Dispatchers.resetMain()
        }
    }
}
