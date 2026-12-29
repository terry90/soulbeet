package org.soulbeet.media

import android.os.Bundle
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionResult
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.util.concurrent.ExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PhoneQueueRestoreTest {
    private val saved = FfiPersistedPlaybackSession(
        queueTrackIds = listOf("a", "b", "a"),
        currentIndex = 2u,
        positionMs = 42_000uL,
        isPlaying = true,
        sourceLabel = "Road trip",
        updatedAt = 123L,
        shuffleOrder = listOf(1u, 2u, 0u),
        endlessIndices = listOf(2u),
    )

    private suspend fun withService(
        core: FakeCoreClient,
        check: suspend (SoulbeetMediaLibraryService, Player) -> Unit,
    ) {
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val caller = MediaSession.ControllerInfo.createTestOnlyControllerInfo(
                service.get().packageName, 1, 1, 1, 1, true, Bundle.EMPTY,
            )
            val session = requireNotNull(service.get().onGetSession(caller))
            check(service.get(), session.player)
        } finally {
            service.destroy()
            PlaybackSessionStore.awaitPendingSave()
            SoulbeetCoreProvider.clear()
            SoulbeetMediaRepository.shared.reset()
        }
    }

    @Test
    fun reopeningRestoresTheExactOccurrencePausedWithoutReplacingTheSavedQueue() = runTest {
        val prefetch = CompletableDeferred<Unit>()
        val core = object : FakeCoreClient() {
            override suspend fun prefetchQueue(
                queueTrackIds: List<String>,
                currentIndex: UInt,
                profile: FfiAudioQualityProfile,
                isWifi: Boolean,
            ): List<String> {
                prefetch.complete(Unit)
                return emptyList()
            }
        }
        core.persistedSession = saved
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        core.tracksById["b"] = FakeCoreClient.sampleTrack("b", durationSecs = 315L)
        withService(core) { service, player ->
            assertEquals(0, player.mediaItemCount)
            assertEquals(SessionResult.RESULT_SUCCESS, service.restorePhoneQueue().resultCode)
            assertEquals(Player.STATE_IDLE, player.playbackState)
            assertFalse(player.playWhenReady)
            assertTrue(player.shuffleModeEnabled)
            assertEquals(42_000L, player.currentPosition)
            val phone = SoulbeetMediaRepository.shared.playbackState.value
            assertEquals(saved.queueTrackIds, phone.queueTrackIds)
            assertEquals(listOf(1, 2, 0), phone.shuffleOrder)
            assertEquals(2, phone.currentIndex)
            assertEquals(42_000L, phone.positionMs)
            assertEquals("Road trip", phone.sourceLabel)
            assertEquals(200_000L, SoulbeetMediaRepository.shared.streamDurationMs("a"))
            assertEquals(315_000L, SoulbeetMediaRepository.shared.streamDurationMs("b"))
            assertEquals(0L, SoulbeetMediaRepository.shared.streamDurationMs("unknown"))
            assertTrue(phone.queueTrackMetas[2].isEndless)
            assertFalse(phone.queueTrackMetas[0].isEndless)
            assertEquals(SessionResult.RESULT_INFO_SKIPPED, service.restorePhoneQueue().resultCode)
            shadowOf(Looper.getMainLooper()).idle()
            assertTrue(core.endlessNextScopes.isEmpty())
            assertTrue(core.playbackSourceCalls.isEmpty())
        }
        assertFalse(prefetch.isCompleted)
        assertEquals(saved, core.persistedSession)
    }

    @Test
    fun repeatedSeeksWithinACachedOffsetDoNotRestartPlayback() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        withService(core) { service, player ->
            assertEquals(SessionResult.RESULT_SUCCESS, service.restorePhoneQueue().resultCode)
            val seeks = mutableListOf<Long>()
            var stops = 0
            var prepares = 0
            val active = object : ForwardingPlayer(player) {
                var seekable = false
                override fun isCurrentMediaItemSeekable() = seekable
                override fun getPlaybackState() = Player.STATE_READY
                override fun stop() { stops++ }
                override fun prepare() { prepares++ }
                override fun seekTo(mediaItemIndex: Int, positionMs: Long) {
                    assertEquals(2, mediaItemIndex)
                    seeks.add(positionMs)
                }
            }
            fun seek(targetMs: Long) {
                assertEquals(SessionResult.RESULT_SUCCESS, service.seekStreamAt(active, targetMs, "a").resultCode)
            }
            seek(136_000L)
            active.seekable = true
            seek(136_000L)
            seek(143_774L)
            seek(146_271L)
            seek(138_781L)
            assertEquals(listOf(0L, 0L, 7_774L, 10_271L, 2_781L), seeks)
            assertEquals(1, stops)
            assertEquals(1, prepares)
            assertEquals(136_000L, SoulbeetMediaRepository.shared.streamBaseOffsetMs.value)

            seek(14_000L)
            assertEquals(2, stops)
            assertEquals(2, prepares)
            assertEquals(14_000L, SoulbeetMediaRepository.shared.streamBaseOffsetMs.value)
            assertFalse(active.playWhenReady)
        }
    }

    @Test
    fun coldStreamRestoresTheLastChosenTimeOnlyOnceAfterTheSeekMapArrives() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        withService(core) { service, player ->
            service.restorePhoneQueue()
            val window = Timeline.Window().apply { isPlaceholder = true }
            assertNull(service.takeStreamResumePosition(window, streaming = true))
            window.isPlaceholder = false
            assertEquals(42_000L, service.takeStreamResumePosition(window, streaming = true))
            assertNull(service.takeStreamResumePosition(window, streaming = true))

            player.seekTo(player.currentMediaItemIndex, 76_000L)
            assertEquals(76_000L, service.takeStreamResumePosition(window, streaming = true))
            player.seekTo(player.currentMediaItemIndex, 37_000L)
            window.isSeekable = true
            assertNull(service.takeStreamResumePosition(window, streaming = true))
            window.isSeekable = false
            assertNull(service.takeStreamResumePosition(window, streaming = true))
            player.seekTo(player.currentMediaItemIndex, 21_000L)
            assertNull(service.takeStreamResumePosition(window, streaming = false))
            player.seekTo(player.currentMediaItemIndex, 30_000L)
            player.seekTo(player.currentMediaItemIndex, 0L)
            assertNull(service.takeStreamResumePosition(window, streaming = true))
            player.seekTo(player.currentMediaItemIndex, 31_000L)
            player.seekTo(0, 0L)
            assertNull(service.takeStreamResumePosition(window, streaming = true))
        }
    }

    @Test
    fun seeingOnlyAvailableTracksDoesNotForgetMissingOnesAndAnEditStillSaves() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        core.tracksById["a"] = FakeCoreClient.sampleTrack("a")
        withService(core) { service, player ->
            service.restorePhoneQueue()
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals(2, player.mediaItemCount)
            assertEquals(1, player.currentMediaItemIndex)
        }
        assertEquals(saved, core.persistedSession)
        core.tracksById["b"] = FakeCoreClient.sampleTrack("b")
        withService(core) { service, player ->
            service.restorePhoneQueue()
            assertEquals(3, player.mediaItemCount)
            player.seekTo(1, 17_000L)
            shadowOf(Looper.getMainLooper()).idle()
        }
        assertEquals(1u, core.persistedSession?.currentIndex)
        assertEquals(17_000uL, core.persistedSession?.positionMs)
    }

    private fun SoulbeetMediaLibraryService.requestResumption(): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
        val caller = MediaSession.ControllerInfo.createTestOnlyControllerInfo(
            "com.android.systemui", 1, 1, 1, 1, true, Bundle.EMPTY,
        )
        val callback = javaClass.getDeclaredField("libraryCallback")
            .apply { isAccessible = true }.get(this) as MediaSession.Callback
        return callback.onPlaybackResumption(requireNotNull(onGetSession(caller)), caller)
    }

    private fun <T> ListenableFuture<T>.finish(): T {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
        while (!isDone && System.nanoTime() < deadline) {
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(2)
        }
        shadowOf(Looper.getMainLooper()).idle()
        return get(0, TimeUnit.MILLISECONDS)
    }

    @Test
    fun recentMediaCardDoesNotConsumeThePhoneRestore() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        withService(core) { service, player ->
            // Media3 reads one item for System UI without installing the returned queue.
            val recent = service.requestResumption().finish()
            assertEquals(2, recent.startIndex)
            assertEquals(0, player.mediaItemCount)
            assertEquals(SessionResult.RESULT_SUCCESS, service.restorePhoneQueue().resultCode)
            assertEquals(2, player.currentMediaItemIndex)
            assertEquals(42_000L, player.currentPosition)
            assertFalse(player.playWhenReady)
        }
        assertEquals(saved, core.persistedSession)
    }

    @Test
    fun openingDuringResumptionWaitsForTheCarOrRestoresPausedAfterACardRead() = runTest {
        for (play in listOf(false, true)) {
            val reading = CompletableDeferred<Unit>()
            val release = CompletableDeferred<Unit>()
            val reads = AtomicInteger()
            val core = object : FakeCoreClient() {
                override suspend fun loadPlaybackSession(): FfiPersistedPlaybackSession {
                    reads.incrementAndGet()
                    if (reading.complete(Unit)) release.await()
                    return saved
                }
            }
            saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
            withService(core) { service, player ->
                val request = service.requestResumption()
                reading.await()
                // A second metadata request finishes before the first one.
                service.requestResumption().finish()
                val phone = async(start = CoroutineStart.UNDISPATCHED) { service.restorePhoneQueue() }
                assertFalse(phone.isCompleted)
                if (play) {
                    request.addListener({
                        val resumed = request.get()
                        player.setMediaItems(resumed.mediaItems, resumed.startIndex, resumed.startPositionMs)
                        player.play()
                    }, { it.run() })
                }
                release.complete(Unit)
                request.finish()
                val expected = if (play) SessionResult.RESULT_INFO_SKIPPED else SessionResult.RESULT_SUCCESS
                assertEquals(expected, phone.await().resultCode)
                assertEquals(if (play) 2 else 3, reads.get())
                assertEquals(42_000L, player.currentPosition)
                assertEquals(play, player.playWhenReady)
            }
        }
    }

    @Test
    fun goingOnlineCanRestoreASavedQueueWithNoDownloads() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        core.offlineOnlyFlag = true
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        withService(core) { service, player ->
            service.restorePhoneQueue()
            assertEquals(0, player.mediaItemCount)
            val failed = runCatching { service.requestResumption().finish() }.exceptionOrNull()
            assertTrue(failed is ExecutionException && failed.cause is UnsupportedOperationException)
            core.setOfflineOnly(false)
            service.restorePhoneQueue()
            assertEquals(3, player.mediaItemCount)
            assertEquals(2, player.currentMediaItemIndex)
            assertEquals(42_000L, player.currentPosition)
        }
        assertEquals(saved, core.persistedSession)
    }

    @Test
    fun clearingARestoredQueueSurvivesServiceRecreation() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        core.tracksById["a"] = FakeCoreClient.sampleTrack("a")
        withService(core) { service, player ->
            service.restorePhoneQueue()
            player.clearMediaItems()
        }
        withService(core) { service, player ->
            service.restorePhoneQueue()
            assertEquals(0, player.mediaItemCount)
        }
    }

    @Test
    fun anEmptyPlayerAfterAnExplicitClearStaysEmpty() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        core.tracksById["a"] = FakeCoreClient.sampleTrack("a")
        withService(core) { service, player ->
            player.clearMediaItems()
            assertEquals(SessionResult.RESULT_INFO_SKIPPED, service.restorePhoneQueue().resultCode)
            assertEquals(0, player.mediaItemCount)
        }
    }

    @Test
    fun slowRestoreCannotOverwriteANewerSelectionOrAnotherAccount() = runTest {
        for (switchAccount in listOf(false, true)) {
            val resumeRead = CompletableDeferred<Unit>()
            val core = object : FakeCoreClient() {
                override suspend fun loadPlaybackSession(): FfiPersistedPlaybackSession {
                    resumeRead.await()
                    return saved
                }
            }
            core.tracksById["a"] = FakeCoreClient.sampleTrack("a")
            withService(core) { service, player ->
                val result = async(start = CoroutineStart.UNDISPATCHED) { service.restorePhoneQueue() }
                if (switchAccount) {
                    SoulbeetCoreProvider.install(FakeCoreClient())
                } else {
                    player.setMediaItem(MediaItem.fromUri("file:///example/new.flac").buildUpon().setMediaId("new").build())
                }
                resumeRead.complete(Unit)
                assertEquals(SessionResult.RESULT_INFO_SKIPPED, result.await().resultCode)
                assertEquals(if (switchAccount) null else "new", player.currentMediaItem?.mediaId)
            }
        }
    }

    @Test
    fun interruptedOffsetPlaybackRetainsTheAbsolutePositionForRetryAndRestart() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        withService(core) { service, player ->
            assertEquals(SessionResult.RESULT_SUCCESS, service.restorePhoneQueue().resultCode)
            assertEquals(SessionResult.RESULT_SUCCESS, service.seekStreamAt(player, 136_000L, "a").resultCode)
            player.seekTo(player.currentMediaItemIndex, 7_000L)
            val repository = SoulbeetMediaRepository.shared
            assertEquals(143_000L, repository.playbackState.value.positionMs)

            // Stop releases the period just as a fatal loader failure does.
            player.stop()
            assertEquals(Player.STATE_IDLE, player.playbackState)
            assertEquals(143_000L, repository.playbackState.value.positionMs)
            assertEquals(143_000L, repository.streamBaseOffsetMs.value)
            assertEquals(200_000L, repository.playbackState.value.durationMs)
            player.prepare()
            assertEquals(143_000L, repository.playbackState.value.positionMs)
            assertFalse(player.playWhenReady)
        }
        assertEquals(143_000uL, core.persistedSession?.positionMs)
    }

    @Test
    fun newerIdleSeekOverridesInterruptedOffsetAndTrackChangeClearsIt() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        withService(core) { service, player ->
            service.restorePhoneQueue()
            service.seekStreamAt(player, 136_000L, "a")
            player.stop()
            val repository = SoulbeetMediaRepository.shared
            player.seekTo(200_000L)
            assertEquals(199_000L, repository.playbackState.value.positionMs)
            player.seekTo(0L)
            assertEquals(0L, repository.playbackState.value.positionMs)
            assertEquals(200_000L, repository.effectiveDurationMs(64_000L))
            player.seekTo(86_000L)
            assertEquals(86_000L, repository.playbackState.value.positionMs)
            player.seekTo(player.currentMediaItemIndex, 21_500L)
            assertEquals(21_500L, repository.playbackState.value.positionMs)
            assertEquals(Player.STATE_IDLE, player.playbackState)
            player.prepare()
            assertEquals(21_500L, repository.playbackState.value.positionMs)
            player.stop()
            player.seekTo(0L)
            player.seekTo(1, 0L)
            assertEquals(64_000L, repository.effectiveDurationMs(64_000L))
            assertEquals(0L, repository.streamBaseOffsetMs.value)
            assertEquals(0L, repository.playbackState.value.positionMs)
        }
    }

    @Test
    fun idleSeekIntoRetainedOffsetKeepsAbsoluteTargetForAnUnseekableRetry() = runTest {
        val core = FakeCoreClient()
        core.persistedSession = saved
        saved.queueTrackIds.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        withService(core) { service, player ->
            service.restorePhoneQueue()
            service.seekStreamAt(player, 136_000L, "a")
            player.stop()
            // A retained response gets the seek relative to the beginning of that response.
            val media3 = (player as ForwardingPlayer).wrappedPlayer
            media3.seekTo(media3.currentMediaItemIndex, 7_000L)
            val window = Timeline.Window().apply { isPlaceholder = false }
            assertEquals(143_000L, SoulbeetMediaRepository.shared.playbackState.value.positionMs)
            assertEquals(143_000L, service.takeStreamResumePosition(window, streaming = true))
            media3.seekTo(media3.currentMediaItemIndex, 0L)
            assertNull(service.takeStreamResumePosition(window, streaming = true))
        }
    }
}
