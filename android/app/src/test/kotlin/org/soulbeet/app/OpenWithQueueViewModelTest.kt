package org.soulbeet.app

import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiRefusedDecision
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class OpenWithQueueViewModelTest {
    private val app get() = ApplicationProvider.getApplicationContext<SoulbeetApplication>()
    private val queue = listOf("lantern", "frame")

    private val dispatcher = UnconfinedTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    @Before
    fun setUp() = SoulbeetMediaRepository.shared.reset()

    @After
    fun tearDown() {
        app.connectController.controlled.forget()
        SoulbeetCoreProvider.clear()
        SoulbeetMediaRepository.shared.reset()
    }

    // Outside runTest so playback and Connect can both replay during construction.
    private fun openApp() = models.own(MainViewModel(app)).uiState.value

    @Test
    fun aRunningServiceCanReportPendingChangesAsTheScreenOpens() {
        var reads = 0
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun takeRefusedDecisions(): List<FfiRefusedDecision> {
                reads++
                return emptyList()
            }
        }
        SoulbeetCoreProvider.install(core)
        models.own(MainViewModel(app, ioDispatcher = dispatcher))
        assertEquals(1, reads)
    }

    @Test
    fun theAppOpensWhileTheServiceHasAQueue() {
        preparePausedQueue()
        val state = openApp()
        assertEquals("lantern", state.playback.currentTrackId)
        assertEquals(queue, state.playback.queueTrackIds)
    }

    @Test
    fun reopeningRestoresControlOfTheTv() {
        controlTvWithoutScreen()
        val state = openApp()
        assertEquals("tv", state.controlledDeviceId)
        assertEquals("sunrise", state.effectivePlayback.currentTrackId)
    }

    @Test
    fun reopeningRestoresControlOfTheTvAndKeepsThePausedPhoneQueue() {
        preparePausedQueue()
        controlTvWithoutScreen()
        val state = openApp()
        assertEquals("tv", state.controlledDeviceId)
        assertEquals("sunrise", state.effectivePlayback.currentTrackId)
        assertEquals("lantern", state.playback.currentTrackId)
        assertEquals(queue, state.playback.queueTrackIds)
        assertEquals(false, state.playback.isPlaying)
    }

    private fun controlTvWithoutScreen() {
        val controller = app.connectController
        val snapshot = remoteSnapshot(listOf("sunrise"), pending = false)
        val tv = FfiConnectDevice("tv", "Living room", FfiDevicePlatform.ANDROID, true, 1_000L, snapshot)
        controller.updateCachedConnectState(FfiConnectState(true, listOf(tv), tv.deviceId, emptyMap()))
        val shown = MediaPlaybackUiState(currentTrackId = "sunrise", sourceLabel = tv.name, isRemoteControlling = true)
        controller.controlled.showOnScreen(ControlledPlayer(tv.deviceId, shown, {}, {}, { _, _ -> }))
        controller.goOnWithoutScreen()
    }

    private fun preparePausedQueue() {
        SoulbeetMediaRepository.shared.updateActiveTrack(
            trackId = "lantern",
            title = "Lantern",
            artist = "Ada",
            album = "Lights",
            coverArtId = null,
            durationMs = 180_000L,
            queueTrackIds = queue,
            currentIndex = 0,
            isPendingDiscovery = false,
            isStarred = false,
            userRating = 0,
            isOfflineCached = false,
            sourceLabel = null,
        )
    }
}
