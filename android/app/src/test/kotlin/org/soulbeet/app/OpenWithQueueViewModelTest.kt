package org.soulbeet.app

import android.app.Application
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
import org.soulbeet.media.SoulbeetMediaRepository

/** The media service can have a queue before the screen opens. The main thread then shows it at once. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class OpenWithQueueViewModelTest {
    private val dispatcher = UnconfinedTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    @Before
    fun setUp() = SoulbeetMediaRepository.shared.reset()

    @After
    fun tearDown() = SoulbeetMediaRepository.shared.reset()

    @Test
    fun theAppOpensWhileTheServiceHasAQueue() {
        val queue = listOf("lantern", "frame")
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

        // Not in runTest: there the first look at the queue would wait until the model is complete.
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>()))

        assertEquals("lantern", vm.uiState.value.playback.currentTrackId)
        assertEquals(queue, vm.uiState.value.playback.queueTrackIds)
    }
}
