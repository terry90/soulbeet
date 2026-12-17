package org.soulbeet.media

import android.content.Context
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.util.Util
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import androidx.test.core.app.ApplicationProvider
import com.google.common.util.concurrent.MoreExecutors
import com.google.common.util.concurrent.SettableFuture
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class TransportIntentTest {
    private fun song(id: String) = MediaItem.Builder().setMediaId(id).setUri("file:///example/$id.mp3").build()

    private fun player() = ExoPlayer.Builder(ApplicationProvider.getApplicationContext<Context>()).build()

    private fun controller(name: String, version: Int = 1) =
        MediaSession.ControllerInfo.createTestOnlyControllerInfo(name, 1, 1, version, 1, true, Bundle.EMPTY)

    @Test
    fun naturalTransitionsRetireTheSeedButPreserveAnExplicitSelection() = runTest {
        val source = player()
        try {
            source.setMediaItem(song("seed"))
            for (reason in listOf(Player.MEDIA_ITEM_TRANSITION_REASON_AUTO, Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT)) {
                val intent = TransportIntent()
                val request = intent.advance()
                val result = intent.resolveSelection(request, clear = false, onRejected = { error("Lost selection") }) {
                    intent.advance(transitionReason = reason)
                    // Even a repeat of the same recording is a different occurrence.
                    assertFalse(intent.canCommitRadio(request, source, "seed"))
                    HydratedQueueResult(listOf(song("requested")), 0, 0)
                }
                assertEquals("requested", result.items.single().mediaId)
            }
        } finally {
            source.release()
        }
    }

    @Test
    fun idlePauseAndExplicitSkipStillCancelPendingPlayFromSearch() = runTest {
        val source = player()
        val intent = TransportIntent()
        val session = SessionTransportPlayer(source, { null }, { intent.advance() })
        try {
            for (action in listOf<() -> Unit>(
                { session.pause() },
                { session.playWhenReady = false },
                { intent.advance(transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_SEEK) },
            )) {
                val result = runCatching {
                    intent.resolveSelection(intent.advance(), clear = false, onRejected = { assertEquals(null, it) }) {
                        action()
                        HydratedQueueResult(listOf(song("requested")), 0, 0)
                    }
                }
                assertTrue(result.exceptionOrNull() is UnsupportedOperationException)
                assertFalse(source.playWhenReady)
            }
        } finally {
            source.release()
        }
    }

    @Test
    fun failedSetIgnoresOnlyPlaybackCommandsInThatControllersInteraction() {
        val source = player()
        val phone = controller("phone")
        val car = controller("car")
        var caller = phone
        val session = SessionTransportPlayer(source, { caller }, { error("Unexpected idle pause") })
        try {
            source.setMediaItems(listOf(song("a"), song("b")), 1, 42_000L)
            session.rejectSelection(phone)
            session.prepare()
            Util.handlePlayButtonAction(session)
            session.seekToDefaultPosition()
            assertEquals(Player.STATE_IDLE, source.playbackState)
            assertFalse(source.playWhenReady)
            assertEquals("b", source.currentMediaItem?.mediaId)
            assertEquals(42_000L, source.currentPosition)

            caller = car
            session.play()
            assertTrue(source.playWhenReady)
            caller = phone
            session.pause()
            assertTrue(source.playWhenReady)
            session.finishInteraction(phone)
            session.pause()
            assertFalse(source.playWhenReady)
            session.play()
            assertTrue(source.playWhenReady)
        } finally {
            source.release()
        }
    }

    @Test
    fun legacyRejectionCannotSwallowTheNextStandalonePlay() {
        val source = player()
        val car = controller("car", MediaSession.ControllerInfo.LEGACY_CONTROLLER_VERSION)
        val session = SessionTransportPlayer(source, { car }, {})
        try {
            source.setMediaItem(song("a"))
            session.rejectSelection(car)
            session.play()
            assertTrue(source.playWhenReady)
        } finally {
            source.release()
        }
    }

    @Test
    fun cancelledResumptionCannotPlayTheNewPausedSelection() {
        val source = player()
        val session = SessionTransportPlayer(source, { null }, {})
        try {
            val pending = SettableFuture.create<Unit>()
            val guarded = session.guardResumption(pending)
            // MediaSessionImpl invokes this helper even in its resumption failure callback.
            guarded.addListener({ Util.handlePlayButtonAction(session) }, MoreExecutors.directExecutor())
            source.setMediaItem(song("replacement"), 7_000L)
            pending.setException(UnsupportedOperationException("Superseded"))
            assertEquals(Player.STATE_IDLE, source.playbackState)
            assertFalse(source.playWhenReady)
            assertEquals(7_000L, source.currentPosition)
            session.play()
            assertTrue(source.playWhenReady)
        } finally {
            source.release()
        }
    }

    @Test
    fun missedVoiceSelectionReportsOnceAndPreservesQueuePositionAndPlaybackIntent() = runTest {
        val player = player()
        val intent = TransportIntent()
        val messages = mutableListOf<String>()
        try {
            player.setMediaItems(listOf(song("a"), song("b")), 1, 42_000L)
            player.playWhenReady = true
            val requested = MediaItem.Builder().setRequestMetadata(
                MediaItem.RequestMetadata.Builder().setSearchQuery("Play something absent").build(),
            ).build()
            val result = runCatching {
                val resolved = intent.resolveSelection(intent.advance(), clear = false, onRejected = { messages.add(requireNotNull(it).message) }) {
                    MediaLibraryResolver.resolveSetMediaItems(
                        FakeCoreClient(), listOf(requested), C.INDEX_UNSET, C.TIME_UNSET, "org.soulbeet.art",
                    )
                }
                // Legacy Media3 applies every successful result, including an empty one.
                player.setMediaItems(resolved.items, resolved.startIndex, resolved.startPositionMs)
            }
            assertTrue(result.exceptionOrNull() is UnsupportedOperationException)
            assertEquals(listOf("I couldn’t find that song."), messages)
            assertEquals(2, player.mediaItemCount)
            assertEquals("b", player.currentMediaItem?.mediaId)
            assertEquals(42_000L, player.currentPosition)
            assertTrue(player.playWhenReady)
        } finally {
            player.release()
        }
    }

    @Test
    fun unavailableLibraryCannotClearQueueButDeliberateClearRequiresNoLookup() = runTest {
        val intent = TransportIntent()
        val messages = mutableListOf<String>()
        val failed = runCatching {
            intent.resolveSelection(intent.advance(), clear = false, onRejected = { messages.add(requireNotNull(it).message) }) { null }
        }
        assertTrue(failed.isFailure)
        assertEquals(1, messages.size)
        val cleared = intent.resolveSelection(intent.advance(), clear = true, onRejected = { error("Unexpected rejection: $it") }) {
            error("A clear must not wait for the library")
        }
        assertTrue(cleared.items.isEmpty())
    }

    @Test
    fun lateSelectionCannotOverrideANewerSelectionOrClear() = runTest {
        for (clear in listOf(false, true)) {
            val intent = TransportIntent()
            val station = CompletableDeferred<HydratedQueueResult>()
            val rejected = mutableListOf<String?>()
            val stale = async(start = CoroutineStart.UNDISPATCHED) {
                runCatching {
                    intent.resolveSelection(intent.advance(), clear = false, onRejected = { rejected.add(it?.message) }) {
                        station.await()
                    }
                }
            }
            val latest = intent.resolveSelection(intent.advance(), clear, onRejected = { error("Unexpected rejection: $it") }) {
                HydratedQueueResult(listOf(song("b")), 0, 0)
            }
            station.complete(HydratedQueueResult(listOf(song("a")), 0, 0))
            assertTrue(stale.await().exceptionOrNull() is UnsupportedOperationException)
            // A stale requester still needs its optimistic queue refreshed, without an error toast.
            assertEquals(listOf<String?>(null), rejected)
            assertEquals(if (clear) emptyList() else listOf("b"), latest.items.map { it.mediaId })
        }
    }

    @Test
    fun radioRequiresTheOriginalActiveOccurrenceEvenWhenAReplacementStartsWithTheSameSong() {
        val player = player()
        val intent = TransportIntent()
        try {
            player.setMediaItem(song("a"))
            val request = intent.advance()
            assertTrue(intent.canCommitRadio(request, player, "a"))
            player.clearMediaItems()
            assertFalse(intent.canCommitRadio(request, player, "a"))
            intent.advance()
            player.setMediaItems(listOf(song("a"), song("b")))
            assertFalse(intent.canCommitRadio(request, player, "a"))
            assertFalse(intent.canCommitRadio(intent.generation, player, "b"))
        } finally {
            player.release()
        }
    }

    @Test
    fun retryPreparesOnceWithoutCallingPlayAndRespectsAudioFocus() = runTest {
        val source = player()
        val intent = TransportIntent()
        try {
            source.setMediaItem(song("a"))
            source.playWhenReady = true
            val active = object : ForwardingPlayer(source) {
                var prepares = 0
                var suppressed = true
                override fun getPlaybackSuppressionReason() = if (suppressed) {
                    Player.PLAYBACK_SUPPRESSION_REASON_TRANSIENT_AUDIO_FOCUS_LOSS
                } else {
                    Player.PLAYBACK_SUPPRESSION_REASON_NONE
                }

                override fun prepare() {
                    prepares++
                }

                override fun play() {
                    error("A retry must never issue a play command")
                }
            }
            intent.retry(intent.advance(), active, 1_000L) { active }
            assertEquals(0, active.prepares)
            active.suppressed = false
            intent.retry(intent.advance(), active, 1_000L) { active }
            assertEquals(1, active.prepares)
        } finally {
            source.release()
        }
    }

    @Test
    fun neitherRetryMayPrepareAfterPauseOrSameSongReplacement() = runTest {
        val player = player()
        val intent = TransportIntent()
        try {
            for (backoff in listOf(1_000L, 2_000L)) {
                player.setMediaItem(song("a"))
                player.playWhenReady = true
                val paused = launch(start = CoroutineStart.UNDISPATCHED) {
                    intent.retry(intent.advance(), player, backoff) { player }
                }
                player.pause()
                paused.join()
                assertFalse(player.playWhenReady)
                assertEquals(Player.STATE_IDLE, player.playbackState)

                player.playWhenReady = true
                val replaced = launch(start = CoroutineStart.UNDISPATCHED) {
                    intent.retry(intent.advance(), player, backoff) { player }
                }
                intent.advance()
                player.setMediaItem(song("a"))
                replaced.join()
                assertEquals(Player.STATE_IDLE, player.playbackState)
            }
        } finally {
            player.release()
        }
    }

    @Test
    fun additiveQueueEditsSurviveAutoAdvancePauseAndChunkedEmptySeedingButStopOnReplaceOrClear() {
        val source = player()
        val intent = TransportIntent()
        val session = SessionTransportPlayer(
            source,
            currentController = { null },
            onIdlePause = { intent.advance() },
            onQueueCleared = { intent.advance(queueReplaced = true) },
        )
        source.addListener(object : Player.Listener {
            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
                intent.advance(transitionReason = reason)
            }

            override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
                if (!playWhenReady) intent.advance()
            }
        })
        try {
            // Chunked >50-track enqueueNext on an empty queue: chunk 0 seeds via enqueueNextOnPlayer
            // (which triggers onPlayWhenReadyChanged(false) and onMediaItemTransition(PLAYLIST_CHANGED)),
            // and chunks 1..2 append via enqueueLastOnPlayer. All 120 tracks must land in exact order.
            val tracks = (0 until 120).map { song("track-$it") }
            val queueRequest = intent.queueReplacementGeneration
            val chunks = tracks.chunked(50)

            assertTrue(intent.isQueueCurrent(queueRequest))
            enqueueNextOnPlayer(source, chunks[0]) {}
            assertTrue("Seeding an empty queue must not invalidate remaining chunks", intent.isQueueCurrent(queueRequest))
            enqueueLastOnPlayer(source, chunks[1]) {}
            assertTrue(intent.isQueueCurrent(queueRequest))
            enqueueLastOnPlayer(source, chunks[2]) {}

            assertEquals(120, source.mediaItemCount)
            assertEquals(
                tracks.map { it.mediaId },
                (0 until source.mediaItemCount).map { source.getMediaItemAt(it).mediaId },
            )
            assertFalse(source.playWhenReady)

            // Natural auto-advance, repeat, pause, and focus loss must NOT invalidate additive edits.
            val editRequest = intent.queueReplacementGeneration
            intent.advance(transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_AUTO)
            assertTrue(intent.isQueueCurrent(editRequest))
            intent.advance(transitionReason = Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT)
            assertTrue(intent.isQueueCurrent(editRequest))
            session.pause()
            assertTrue(intent.isQueueCurrent(editRequest))
            intent.advance() // transient audio focus loss
            assertTrue(intent.isQueueCurrent(editRequest))

            // Explicit queue replacement MUST invalidate pending additive edits.
            intent.advance(queueReplaced = true)
            assertFalse(intent.isQueueCurrent(editRequest))

            // Explicit clearMediaItems() MUST invalidate pending additive edits even if already empty.
            val beforeClear = intent.queueReplacementGeneration
            session.clearMediaItems()
            assertFalse(intent.isQueueCurrent(beforeClear))
            val beforeIdleClear = intent.queueReplacementGeneration
            session.clearMediaItems()
            assertFalse(intent.isQueueCurrent(beforeIdleClear))
        } finally {
            source.release()
        }
    }
}
