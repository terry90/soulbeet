package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiDomainRevisions
import org.soulbeet.core.FfiLibraryPreferences
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class DiscoveryHistoryViewModelTest {
    private val dispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    private class SettingsCore : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        var policy: FfiDiscoveryHistory? = null
        var requests = 0
        var unavailable = false
        var timing = false
        override suspend fun getLibraryPreferences(): FfiLibraryPreferences {
            requests++
            if (unavailable) error("No reply")
            return FfiLibraryPreferences(true, policy?.let { timing })
        }
        override fun discoveryHistorySync() = policy
        override fun oneStarDeletionRead() = true
        override suspend fun refreshDiscoveryHistory() = policy.also { requests++ }
        override suspend fun refreshOneStarDeletion() = true.also { requests++ }
    }

    private suspend fun TestScope.settingsModel(core: SettingsCore): MainViewModel {
        SoulbeetCoreProvider.clear()
        val model = models.own(MainViewModel(ApplicationProvider.getApplicationContext()))
        model.ioDispatcher = dispatcher
        model.uiState.first { !it.isBooting }
        advanceUntilIdle()
        model.coreClientProvider = { core }
        model.updateUiStateForTest {
            it.copy(config = it.config.copy(
                serverUrl = "https://music.test",
                authKind = StoredAuthKind.BEARER,
                authToken = "test",
            ))
        }

        return model
    }

    @Test
    fun openingSettingsReadsSharingHistoryAndDeletionTogetherEvenWithoutHistorySupport() = runTest(dispatcher) {
        val core = SettingsCore()
        val model = settingsModel(core)
        model.setShowSettingsSheet(true)
        advanceUntilIdle()
        assertEquals(1, core.requests)
        assertEquals(true, model.uiState.value.acceptShares)
        assertEquals(true, model.uiState.value.oneStar.enabled)
        assertFalse(model.uiState.value.oneStar.loading)
        assertFalse(model.discoveryHistory.value.supported)
        assertFalse(model.discoveryHistory.value.failed)

        core.policy = FfiDiscoveryHistory("https://music.test", "alice", "device", true, 1L)
        model.loadLibraryPreferences()
        advanceUntilIdle()
        assertEquals(2, core.requests)
        assertEquals(false, model.uiState.value.lrclibWordTiming)
        assertTrue(model.discoveryHistory.value.enabled)
        core.unavailable = true
        model.loadLibraryPreferences()
        advanceUntilIdle()
        assertEquals(3, core.requests)
        assertTrue(model.discoveryHistory.value.failed)
        assertTrue(model.discoveryHistory.value.enabled)
        assertFalse(model.uiState.value.oneStar.loading)
        assertFalse(model.uiState.value.libraryPreferencesLoading)
    }

    @Test
    fun openingSettingsFollowsTimingChangesFromAnotherDeviceWithoutReloadingTheLibrary() = runTest(dispatcher) {
        val core = SettingsCore()
        core.policy = FfiDiscoveryHistory("https://music.test", "alice", "device", true, 1L)
        val model = settingsModel(core)
        model.updateUiStateForTest { it.copy(showSettingsSheet = true, lrclibWordTiming = false) }
        model.onRevisionsSync("server", FfiDomainRevisions(1uL, 1uL, 1uL, 1uL, 1uL, 1uL, 1uL))
        advanceUntilIdle()
        assertEquals(1, core.requests)
        core.timing = true
        model.onDomainChanged("settings", 2uL, null, "lrclib_word_timing")
        advanceUntilIdle()
        assertEquals(2, core.requests)
        assertEquals(true, model.uiState.value.lrclibWordTiming)
        model.setShowSettingsSheet(false)
        model.onDomainChanged("settings", 3uL, null, "lrclib_word_timing")
        advanceUntilIdle()
        assertEquals("Only the safety check for one-star deletion is needed", 3, core.requests)
    }

    @Test
    fun unsupportedOfflineAndLostSaveResponseNeverRepeatOrInventPermission() = runTest(dispatcher) {
        SoulbeetCoreProvider.clear()
        try {
            val model = models.own(MainViewModel(ApplicationProvider.getApplicationContext()))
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
        }
    }
}
