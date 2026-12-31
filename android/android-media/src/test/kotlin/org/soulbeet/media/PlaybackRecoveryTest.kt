package org.soulbeet.media

import android.content.Context
import android.media.AudioManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Bundle
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.media3.session.MediaSession
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLog
import org.robolectric.shadows.ShadowNetworkCapabilities
import org.robolectric.shadows.ShadowSystemClock
import org.robolectric.util.ReflectionHelpers
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.time.Duration
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PlaybackRecoveryTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val core = FakeCoreClient()
    private val opens = AtomicInteger()
    private val repository get() = SoulbeetMediaRepository.shared
    private val notice get() = repository.playbackState.value.notice
    private val unreachable = FfiException.Http("secret.example refused")
    private lateinit var session: MediaSession

    private fun wav(seconds: Int = 40): File = folder.newFile().apply {
        val size = 8_000 * 2 * seconds
        val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
            .put("RIFF".toByteArray()).putInt(36 + size).put("WAVEfmt ".toByteArray())
            .putInt(16).putShort(1).putShort(1).putInt(8_000).putInt(16_000).putShort(2).putShort(16)
            .put("data".toByteArray()).putInt(size)
        writeBytes(header.array() + ByteArray(size))
    }

    private fun setOnline(online: Boolean, unmetered: Boolean = false) {
        val manager = ApplicationProvider.getApplicationContext<Context>()
            .getSystemService(ConnectivityManager::class.java)
        val capabilities = ShadowNetworkCapabilities.newInstance()
        if (online) shadowOf(capabilities).addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        if (unmetered) shadowOf(capabilities).addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        shadowOf(manager).setNetworkCapabilities(manager.activeNetwork, capabilities)
    }

    private fun failWith(error: Exception) {
        core.playbackSourceHandler = { _, _ ->
            opens.incrementAndGet()
            throw error
        }
    }

    private fun saved(id: String, file: File) =
        FfiDownloadOutcome(id, file.path, "wav", null, file.length().toULong(), true, null, 0L, 0L)

    /** Keep the player clock in step with Media3's real threads unless testing a specific delay. */
    private fun waitFor(millis: Long? = null, done: () -> Boolean): Boolean {
        val main = shadowOf(Looper.getMainLooper())
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(30)
        val tick = if (millis == null) 5L else 100L
        var passed = 0L
        fun waiting() = if (millis == null) System.nanoTime() < deadline else passed < millis
        while (waiting()) {
            main.idleFor(Duration.ofMillis(tick))
            if (done()) return true
            Thread.sleep(5L)
            passed += tick
        }
        return done()
    }

    private fun Player.awaitPlaying() {
        val playing = waitFor { isPlaying }
        assertTrue(
            "song=${currentMediaItem?.mediaId}, state=$playbackState, ready=$playWhenReady, " +
                "suppression=$playbackSuppressionReason, notice=$notice, error=$playerError",
            playing,
        )
    }

    /** The words follow the notice a moment later. */
    private fun Player.awaitArtist(words: String) {
        waitFor { mediaMetadata.artist == words }
        assertEquals(words, mediaMetadata.artist)
    }

    private fun playing(vararg ids: String, check: (Player) -> Unit) = runTest {
        repository.reset()
        ids.forEach { core.tracksById[it] = FakeCoreClient.sampleTrack(it) }
        core.persistedSession = FfiPersistedPlaybackSession(
            queueTrackIds = ids.toList(), currentIndex = 0u, positionMs = 0uL, isPlaying = false,
            sourceLabel = null, updatedAt = 1L, shuffleOrder = emptyList(), endlessIndices = emptyList(),
        )
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val caller = MediaSession.ControllerInfo.createTestOnlyControllerInfo(
                service.get().packageName, 1, 1, 1, 1, true, Bundle.EMPTY,
            )
            session = requireNotNull(service.get().onGetSession(caller))
            val player = session.player
            service.get().restorePhoneQueue()
            player.prepare()
            player.play()
            check(player)
        } finally {
            service.destroy()
            PlaybackSessionStore.awaitPendingSave()
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
    }

    @Test
    fun aServerThatDoesNotAnswerIsAskedAFewTimesThenTheListenerDecides() {
        setOnline(true)
        failWith(unreachable)
        playing("a", "b") { player ->
            assertTrue(waitFor { notice == PlaybackNotice.Trying })
            player.awaitArtist("Trying again…")
            assertEquals(Player.STATE_BUFFERING, player.playbackState)
            assertNull(player.playerError)
            assertTrue(player.playWhenReady)

            assertTrue(waitFor { notice == PlaybackNotice.Failed(PlaybackFailure.SERVER) })
            player.awaitArtist("Server not answering")
            assertEquals("Server not answering", player.playerError?.message)
            assertEquals("a", player.currentMediaItem?.mediaId)
            assertEquals("its notification stays", Player.STATE_READY, player.playbackState)
            assertFalse("the next press plays", player.playWhenReady)
            val asked = opens.get()
            waitFor(20_000L) { false }
            assertEquals("nobody asks behind the listener's back", asked, opens.get())

            player.play()
            assertEquals(PlaybackNotice.Retrying, notice)
            assertNull(player.playerError)
            assertTrue(waitFor { notice is PlaybackNotice.Failed })
            assertTrue(opens.get() > asked)

            val file = wav()
            core.playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(file.path, "wav", null) }
            player.play()
            player.awaitPlaying()
            assertTrue(waitFor { notice == null })
            assertTrue(waitFor { player.mediaMetadata.artist != "Retrying…" })
            val current = checkNotNull(player.currentMediaItem).mediaId
            assertEquals(FakeCoreClient.sampleTrack(current).artistName, player.mediaMetadata.artist)
            assertNull(player.playerError)
        }
    }

    @Test
    fun aPauseEndsTheAttemptAndPlayStartsANewOne() {
        setOnline(true)
        failWith(unreachable)
        playing("a") { player ->
            assertTrue(waitFor { notice == PlaybackNotice.Trying })
            player.pause()
            waitFor(500L) { false }
            assertNull(notice)
            val asked = opens.get()
            waitFor(10_000L) { false }
            assertEquals(asked, opens.get())
            assertEquals(Player.STATE_READY, player.playbackState)
            player.play()
            assertTrue(waitFor { opens.get() > asked })
        }
    }

    @Test
    fun signOutAnotherSongAndAnotherDeviceEndTheAttempt() {
        setOnline(true)
        val ends = mapOf<String, (Player) -> Unit>(
            "sign-out" to { player -> player.stop(); player.clearMediaItems() },
            "another device" to { player -> player.pause(); repository.setRemoteControlling(true) },
            "another song" to { player -> player.seekToNext() },
        )
        for ((name, end) in ends) {
            val asked = mutableListOf<String>()
            core.playbackSourceHandler = { id, _ ->
                asked += id
                throw unreachable
            }
            playing("a", "b") { player ->
                assertTrue(name, waitFor { notice == PlaybackNotice.Trying })
                end(player)
                waitFor(500L) { false }
                val before = asked.count { it == "a" }
                waitFor(10_000L) { false }
                assertEquals(name, before, asked.count { it == "a" })
                if (name != "another song") assertNull(name, notice)
            }
        }
    }

    @Test
    fun nextLeavesAFailedSongAndPlays() {
        setOnline(true)
        val file = wav()
        core.playbackSourceHandler = { id, _ ->
            if (id == "a") throw FfiException.Subsonic(70L, "gone")
            FfiPlaybackSource.LocalFile(file.path, "wav", null)
        }
        playing("a", "b") { player ->
            assertTrue(waitFor { notice == PlaybackNotice.Failed(PlaybackFailure.MISSING) })
            player.seekToNext()
            player.awaitPlaying()
            assertEquals("b", player.currentMediaItem?.mediaId)
            assertTrue(waitFor { notice == null })
        }
    }

    @Test
    fun aSongThatIsNotSavedMakesRoomForASavedOneAndSaysSo() {
        setOnline(false)
        val file = wav()
        core.offlineTracks += saved("b", file)
        core.playbackSourceHandler = { id, _ ->
            if (id != "b") throw unreachable
            FfiPlaybackSource.LocalFile(file.path, "wav", null)
        }
        val said = mutableListOf<String>()
        val scope = CoroutineScope(Dispatchers.Unconfined)
        playing("a", "b") { player ->
            // Only now, as the reset before it makes a new flow.
            scope.launch { repository.skippedToSaved.collect { said += it.title } }
            player.awaitPlaying()
            assertEquals("b", player.currentMediaItem?.mediaId)
            assertEquals(listOf(FakeCoreClient.sampleTrack("a").title), said)
            assertNull(notice)
        }
        scope.cancel()
    }

    @Test
    fun withoutASavedSongTheReasonStays() {
        setOnline(false)
        failWith(unreachable)
        playing("a", "b") { player ->
            assertTrue(waitFor { notice == PlaybackNotice.Failed(PlaybackFailure.OFFLINE) })
            assertEquals("a", player.currentMediaItem?.mediaId)
        }
    }

    @Test
    fun aLostConnectionGetsTheSameTwoAttempts() {
        setOnline(false)
        failWith(unreachable)
        playing("a", "b") { _ ->
            assertTrue(waitFor { notice == PlaybackNotice.Trying })
            val once = opens.get()
            assertTrue(waitFor { notice == PlaybackNotice.Failed(PlaybackFailure.OFFLINE) })
            assertEquals("the song and two attempts", 3 * once, opens.get())
            waitFor(20_000L) { false }
            assertEquals(3 * once, opens.get())
        }
    }

    @Test
    fun aConnectionThatIsBackStartsTheAttemptAtOnce() {
        setOnline(false)
        failWith(unreachable)
        val manager = ApplicationProvider.getApplicationContext<Context>()
            .getSystemService(ConnectivityManager::class.java)
        playing("a") { player ->
            assertTrue(waitFor { notice == PlaybackNotice.Trying })
            val file = wav()
            core.playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(file.path, "wav", null) }
            assertTrue("it waits", repository.sourceLost)
            setOnline(true)
            val network = checkNotNull(manager.activeNetwork)
            for (callback in shadowOf(manager).networkCallbacks.toList()) {
                callback.onCapabilitiesChanged(network, checkNotNull(manager.getNetworkCapabilities(network)))
            }
            assertTrue("at once", waitFor(300L) { !repository.sourceLost })
            player.awaitPlaying()
        }
        assertTrue(shadowOf(manager).networkCallbacks.isEmpty())
    }

    @Test
    fun aQueueOfBrokenSavedSongsComesToAnEnd() {
        setOnline(false)
        core.offlineOnlyFlag = true
        for (id in listOf("a", "b", "c")) {
            core.offlineTracks += saved(id, folder.newFile().apply { writeText("broken") })
        }
        core.playbackSourceHandler = { id, _ ->
            FfiPlaybackSource.LocalFile(core.offlineTracks.first { it.trackId == id }.localPath, "wav", null)
        }
        playing("a", "b", "c") { player ->
            player.repeatMode = Player.REPEAT_MODE_ALL
            assertTrue(waitFor { player.currentMediaItem?.mediaId == "c" && notice is PlaybackNotice.Failed })
            waitFor(20_000L) { false }
            assertEquals("repeat does not start it over", "c", player.currentMediaItem?.mediaId)
            assertTrue(notice is PlaybackNotice.Failed)
        }
    }

    /** Robolectric has no decoder for ALAC either, as most phones. */
    private fun alac(): File {
        val song = checkNotNull(javaClass.getResourceAsStream("/silence-alac.m4a")).use { it.readBytes() }
        return folder.newFile().apply { writeBytes(song) }
    }

    private val opus320 = FfiAudioQualityProfile.CustomTranscode("opus", 320u)

    @Test
    fun aSongWithoutADecoderHereIsConvertedByTheServer() {
        setOnline(true, unmetered = true)
        val original = alac()
        val converted = wav()
        core.downloadTrackHandler = { _, _, _ -> throw unreachable }
        val asked = CopyOnWriteArrayList<FfiAudioQualityProfile>()
        core.playbackSourceHandler = { _, profile ->
            asked += profile
            if (profile == opus320) FfiPlaybackSource.LocalFile(converted.path, "opus", 320u)
            else FfiPlaybackSource.LocalFile(original.path, "m4a", 683u)
        }
        playing("a") { player ->
            assertTrue(waitFor { asked.contains(opus320) })
            player.awaitPlaying()
            assertTrue(player.currentTracks.isTypeSelected(C.TRACK_TYPE_AUDIO))
            assertNull(notice)
            assertEquals("once each", listOf(FfiAudioQualityProfile.LosslessFlac, opus320), asked.toList())
        }
    }

    /** The saved [copy] of "a" cannot be played here, and the server converts the song. */
    private fun savedOriginal(
        copy: File,
        openMs: Long = 0L,
        check: (List<Triple<String, FfiAudioQualityProfile, Boolean>>) -> Unit,
    ) {
        val stream = wav()
        val downloads = CopyOnWriteArrayList<Triple<String, FfiAudioQualityProfile, Boolean>>()
        core.playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(copy.path, "m4a", 683u) }
        core.streamSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(stream.path, "opus", null) }
        core.downloadTrackHandler = { id, profile, pinned ->
            downloads += Triple(id, profile, pinned)
            // The song plays on whatever becomes of the copy.
            throw unreachable
        }
        playing("a") { player ->
            // The audio output here takes a whole song at once, so only the start tells the place.
            val starts = mutableListOf<Long>()
            player.addListener(object : Player.Listener {
                override fun onPositionDiscontinuity(
                    oldPosition: Player.PositionInfo,
                    newPosition: Player.PositionInfo,
                    reason: Int,
                ) {
                    starts += newPosition.positionMs
                }

                /** The service has opened the stream by now, and the end of the failed one is not told yet. */
                override fun onPlayerError(error: PlaybackException) = Thread.sleep(openMs)
            })
            player.seekTo(12_000L)
            assertTrue(waitFor { player.isPlaying && player.currentTracks.isTypeSelected(C.TRACK_TYPE_AUDIO) })
            assertEquals(12_000L, starts.lastOrNull())
            assertNull(notice)
            check(downloads)
        }
    }

    @Test
    fun aSavedSongWithoutADecoderHereIsStreamedAtOnceAndItsCopyReplaced() {
        setOnline(true, unmetered = true)
        savedOriginal(alac()) { downloads ->
            assertTrue(waitFor { downloads.isNotEmpty() })
            waitFor(5_000L) { false }
            assertEquals(listOf(Triple("a", opus320, false)), downloads.toList())
        }
    }

    @Test
    fun mobileDataOnlyStreamsASavedSongWithoutADecoder() {
        setOnline(true)
        savedOriginal(alac()) { downloads ->
            waitFor(5_000L) { false }
            assertTrue(downloads.isEmpty())
        }
    }

    @Test
    fun aSavedSongThatOnlyFailsToOpenKeepsItsCopy() {
        setOnline(true, unmetered = true)
        savedOriginal(folder.newFile().apply { writeText("broken") }) { downloads ->
            waitFor(5_000L) { false }
            assertTrue(downloads.isEmpty())
        }
    }

    @Test
    fun aStreamThatOpensAtOnceStartsAtThePlaceOfTheSongThatFailed() {
        setOnline(true, unmetered = true)
        savedOriginal(folder.newFile().apply { writeText("broken") }, openMs = 300L) {}
    }

    /** The next play of the song loads it anew. */
    private fun Player.playAgain() {
        stop()
        prepare()
        play()
    }

    @Test
    fun aCopyWithoutADecoderIsReplacedOnTheFirstPlayThatCan() {
        setOnline(true)
        val copy = alac()
        val stream = wav()
        val replaced = wav()
        val streams = AtomicInteger()
        val downloads = AtomicInteger()
        val slow = CountDownLatch(1)
        var saved = FfiPlaybackSource.LocalFile(copy.path, "m4a", 683u)
        core.playbackSourceHandler = { _, _ -> saved.also { opens.incrementAndGet() } }
        core.streamSourceHandler = { _, _ ->
            streams.incrementAndGet()
            FfiPlaybackSource.LocalFile(stream.path, "opus", null)
        }
        core.downloadTrackHandler = { id, _, _ ->
            if (downloads.incrementAndGet() == 1) throw unreachable
            slow.await(20, TimeUnit.SECONDS)
            saved = FfiPlaybackSource.LocalFile(replaced.path, "opus", 160u)
            saved("a", replaced).copy(trackId = id)
        }
        playing("a") { player ->
            fun plays(expected: Int) {
                assertTrue("stream $expected", waitFor { streams.get() == expected && player.isPlaying })
                waitFor(500L) { false }
            }
            plays(1)
            assertEquals("mobile data", 0, downloads.get())

            repository.setIsUnmeteredNetwork(true)
            player.playAgain()
            plays(2)
            assertEquals("this one fails", 1, downloads.get())

            player.playAgain()
            plays(3)
            player.playAgain()
            plays(4)
            assertEquals("one runs already", 2, downloads.get())
            slow.countDown()
            assertTrue(waitFor { saved.format == "opus" })
            waitFor(500L) { false }

            val before = opens.get()
            player.playAgain()
            assertTrue(waitFor { opens.get() > before && player.isPlaying })
            waitFor(500L) { false }
            assertEquals("the new copy plays", 4, streams.get())
            assertEquals(2, downloads.get())
        }
    }

    @Test
    fun oneErrorDoesNotKeepASavedSongOnTheNetwork() {
        setOnline(true, unmetered = true)
        val broken = folder.newFile().apply { writeText("broken") }
        val copy = wav()
        val stream = wav()
        val streams = AtomicInteger()
        val downloads = AtomicInteger()
        var path = broken.path
        core.downloadTrackHandler = { _, _, _ ->
            downloads.incrementAndGet()
            throw unreachable
        }
        core.playbackSourceHandler = { _, _ ->
            opens.incrementAndGet()
            FfiPlaybackSource.LocalFile(path, "flac", null)
        }
        core.streamSourceHandler = { _, _ ->
            streams.incrementAndGet()
            FfiPlaybackSource.LocalFile(stream.path, "opus", null)
        }
        playing("a") { player ->
            assertTrue(waitFor { streams.get() == 1 && player.isPlaying })
            path = copy.path
            val before = opens.get()
            player.playAgain()
            assertTrue(waitFor { opens.get() > before && player.isPlaying })
            waitFor(500L) { false }
            assertEquals("its copy plays again", 1, streams.get())
            assertEquals("and stays as it is", 0, downloads.get())
        }
    }

    @Test
    fun aSongThatStaysSilentIsSaidToBeBroken() {
        setOnline(true, unmetered = true)
        val original = alac()
        val next = wav()
        core.downloadTrackHandler = { _, _, _ -> throw unreachable }
        core.playbackSourceHandler = { id, profile ->
            val file = if (id == "a") original else next
            FfiPlaybackSource.LocalFile(file.path, if (profile == opus320) "opus" else "m4a", null)
        }
        playing("a", "b") { player ->
            assertTrue(waitFor { notice == PlaybackNotice.Failed(PlaybackFailure.LOAD) })
            assertEquals("a", player.currentMediaItem?.mediaId)
            assertFalse(player.playWhenReady)
            player.awaitArtist("Couldn't load this song")
            assertEquals("its notification stays", Player.STATE_READY, player.playbackState)
            assertTrue(repository.sourceLost)

            player.seekToNext()
            player.awaitPlaying()
            assertEquals("b", player.currentMediaItem?.mediaId)
            assertTrue(waitFor { notice == null })
            player.stop()
            assertEquals("a real stop ends it", Player.STATE_IDLE, player.playbackState)
        }
    }

    /** The player gives up on the song while the main thread is busy, so nobody here has heard of it yet. */
    private fun refuseUnheard(answer: CountDownLatch) {
        fun refusals() = ShadowLog.getLogsForTag("ExoPlayerImplInternal").count { "Playback error" in it.msg }
        val before = refusals()
        answer.countDown()
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(30)
        while (refusals() == before) {
            assertTrue("the refusal", System.nanoTime() < deadline)
            ShadowSystemClock.advanceBy(Duration.ofMillis(100L))
            Thread.sleep(5L)
        }
    }

    @Test
    fun aSongThatWasLeftBeforeItsRefusalArrivesTakesNothingFromTheNextOne() {
        setOnline(true)
        val next = wav()
        val ways = mapOf<String, (Player) -> Unit>(
            "removed" to { QueueCutter.cut(it, listOf(0)) },
            "skipped" to { it.seekToNext() },
            "left for another in the queue" to { it.seekTo(1, 0L); it.prepare(); it.play() },
            "left for another queue" to { it.setMediaItem(it.getMediaItemAt(1)); it.prepare(); it.play() },
        )
        for ((name, leave) in ways) {
            for (cause in listOf(unreachable, FfiException.Subsonic(70L, "gone"))) {
                val answer = CountDownLatch(1)
                opens.set(0)
                core.playbackSourceHandler = { id, _ ->
                    if (id == "b") {
                        FfiPlaybackSource.LocalFile(next.path, "wav", null)
                    } else {
                        opens.incrementAndGet()
                        answer.await(20, TimeUnit.SECONDS)
                        throw cause
                    }
                }
                playing("a", "b") { player ->
                    player.repeatMode = Player.REPEAT_MODE_ONE
                    assertTrue(waitFor { opens.get() > 0 })
                    refuseUnheard(answer)
                    assertEquals(Player.STATE_BUFFERING, player.playbackState)
                    leave(player)
                    val said = mutableSetOf<PlaybackNotice>()
                    waitFor { notice?.let(said::add); player.isPlaying || !player.playWhenReady }
                    assertEquals("$name, $cause", emptySet<PlaybackNotice>(), said)
                    assertTrue("$name, $cause", player.isPlaying)
                    assertEquals("b", player.currentMediaItem?.mediaId)
                }
            }
        }
    }

    @Test
    fun withoutAConnectionASavedSongWithoutADecoderMakesRoom() {
        setOnline(false)
        core.offlineOnlyFlag = true
        val files = mapOf("a" to alac(), "b" to wav())
        files.forEach { (id, file) -> core.offlineTracks += saved(id, file) }
        core.playbackSourceHandler = { id, _ -> FfiPlaybackSource.LocalFile(files.getValue(id).path, "m4a", null) }
        playing("a", "b") { player ->
            val shown = mutableListOf<Int>()
            player.addListener(object : Player.Listener {
                override fun onPlaybackStateChanged(playbackState: Int) {
                    shown += player.playbackState
                }
            })
            assertTrue(waitFor { player.currentMediaItem?.mediaId == "b" && player.isPlaying })
            assertNull(notice)
            assertFalse("the notification stays between the songs: $shown", Player.STATE_IDLE in shown)
        }
    }

    @Test
    fun aMissingServerIsSaidAtOnceAndNoSongIsLeftForIt() {
        setOnline(true)
        core.offlineTracks += saved("b", wav())
        failWith(FfiException.NotConfigured("navidrome credentials"))
        playing("a", "b") { player ->
            val seen = mutableSetOf<PlaybackNotice>()
            assertTrue(waitFor { notice?.let(seen::add); notice is PlaybackNotice.Failed })
            assertEquals(setOf<PlaybackNotice>(PlaybackNotice.Failed(PlaybackFailure.NO_SERVER)), seen)
            waitFor(20_000L) { false }
            assertEquals("a", player.currentMediaItem?.mediaId)
            assertEquals("asked once", 1, opens.get())
        }
    }

    @Test
    fun aSyncThatFindsAServerMakesItAnOrdinaryPausedSong() {
        setOnline(true)
        failWith(FfiException.NotConfigured("navidrome credentials"))
        playing("a") { player ->
            assertTrue(waitFor { notice is PlaybackNotice.Failed })
            fun sync(answer: () -> FfiSyncReport) = runBlocking {
                val client = object : CoreClient by core {
                    override suspend fun syncNow(forceFull: Boolean) = answer()
                }
                runCatching { SoulbeetWorkScheduler.syncAndSchedulePins(client, false) {} }
            }
            sync { throw FfiException.NotConfigured("navidrome credentials") }
            assertEquals(PlaybackNotice.Failed(PlaybackFailure.NO_SERVER), notice)

            sync { FfiSyncReport(false, 0uL, 0uL, 0uL, 0uL, 0uL, 0uL, emptyList()) }
            waitFor(500L) { false }
            assertNull(notice)
            assertFalse(player.playWhenReady)
            assertEquals("only Play asks for it", 1, opens.get())
        }
    }

    private fun callTakesTheSound(player: Player) {
        val manager = ApplicationProvider.getApplicationContext<Context>().getSystemService(AudioManager::class.java)
        val request = checkNotNull(shadowOf(manager).lastAudioFocusRequest).audioFocusRequest
        var silenced = false
        player.addListener(object : Player.Listener {
            override fun onPlaybackSuppressionReasonChanged(reason: Int) {
                if (reason != Player.PLAYBACK_SUPPRESSION_REASON_NONE) silenced = true
            }
        })
        ReflectionHelpers.callInstanceMethod<AudioManager.OnAudioFocusChangeListener>(
            request, "getOnAudioFocusChangeListener",
        ).onAudioFocusChange(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT)
        assertTrue(waitFor { silenced })
    }

    @Test
    fun aSongThatFailsDuringACallIsReadyForOnePressAfterwards() {
        setOnline(true)
        val answer = CountDownLatch(1)
        core.playbackSourceHandler = { _, _ ->
            opens.incrementAndGet()
            answer.await(20, TimeUnit.SECONDS)
            throw unreachable
        }
        playing("a", "b") { player ->
            assertTrue(waitFor { opens.get() > 0 })
            callTakesTheSound(player)
            answer.countDown()
            assertTrue(waitFor { notice == PlaybackNotice.Failed(PlaybackFailure.SERVER) })
            assertFalse("the next press plays", player.playWhenReady)
        }
    }

    @Test
    fun aCallDuringTheWaitEndsTheAttemptWithItsReason() {
        setOnline(true)
        failWith(unreachable)
        playing("a", "b") { player ->
            assertTrue(waitFor { notice == PlaybackNotice.Trying })
            callTakesTheSound(player)
            assertTrue(waitFor { notice == PlaybackNotice.Failed(PlaybackFailure.SERVER) })
            val asked = opens.get()
            waitFor(20_000L) { false }
            assertEquals(asked, opens.get())
        }
    }

    @Test
    fun aFailureHereIsNotShownWhileAnotherDevicePlays() {
        val repository = SoulbeetMediaRepository()
        repository.setNotice(PlaybackNotice.Trying)
        repository.setRemoteControlling(true)
        assertNull(repository.playbackState.value.notice)
        repository.setNotice(PlaybackNotice.Failed(PlaybackFailure.LOAD))
        assertNull(repository.playbackState.value.notice)
    }

    @Test
    fun theNotificationDecidesNothingAboutTheSongHereWhileAnotherDevicePlays() {
        val file = wav()
        core.playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(file.path, "wav", null) }
        playing("a") { player ->
            fun buttons() = session.customLayout.map { it.displayName.toString() }
            waitFor { player.isPlaying && buttons().isNotEmpty() }
            val own = listOf("Add to favorites", "Track Radio")
            assertEquals(own, buttons())

            player.pause()
            repository.setRemoteControlling(true)
            waitFor { buttons().isEmpty() }
            assertEquals(emptyList<String>(), buttons())
            repository.setRemoteControlling(false)
            waitFor { buttons() == own }
            assertEquals(own, buttons())
        }
    }

    /** The server knows that the song is staged. Only its mix or its row here says for how long. */
    @Test
    fun aStagedSongThatIsNotSyncedIsNotAskedAbout() {
        val file = wav()
        core.stagedOnServer += "a"
        core.playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(file.path, "wav", null) }
        playing("a") { player ->
            fun buttons() = session.customLayout.map { it.displayName.toString() }
            fun settles(expected: List<String>, name: String) {
                assertTrue(name, waitFor { repository.playbackState.value.activePlay?.isPreview == true })
                waitFor(500L) { false }
                assertEquals(name, expected, buttons())
            }
            settles(listOf("Add to favorites", "Track Radio"), "nobody knows its kind")

            fun play(isSeasonal: Boolean) {
                val staged = FakeCoreClient.sampleTrack("a", isDiscovery = true).copy(isSeasonal = isSeasonal)
                val items = runBlocking {
                    MediaLibraryResolver.hydrateMediaItems(core, listOf(AutoBrowseTree.mapTrack(staged, "art")), "art")
                }
                player.setMediaItems(items)
                player.playAgain()
            }
            play(isSeasonal = true)
            settles(listOf("Add to favorites and library", "Track Radio"), "from its mix")
            assertTrue(repository.playbackState.value.isSeasonal)

            play(isSeasonal = false)
            settles(listOf("Keep", "Skip"), "a pick of the week still waits")

            core.stagedOnServer -= "a"
            play(isSeasonal = true)
            assertTrue(waitFor { repository.playbackState.value.activePlay?.isPreview == false && !repository.playbackState.value.isSeasonal })
            assertEquals("added since the queue was made", listOf("Add to favorites", "Track Radio"), buttons())
        }
    }

    @Test
    fun attemptsEndEvenWhenEachPlaysForAMoment() {
        val attempts = AutomaticAttempts()
        assertEquals(1_000L, attempts.nextDelayMs(0L))
        assertEquals(2_000L, attempts.nextDelayMs(4_000L))
        assertNull(attempts.nextDelayMs(9_000L))
        assertNull(attempts.nextDelayMs(12_000L))
        assertEquals("a new problem later on", 1_000L, attempts.nextDelayMs(60_000L))
    }

    @Test
    fun everyErrorHasOneCause() {
        fun cause(error: Throwable, offlineOnly: Boolean = false, online: Boolean = true) =
            playbackFailureOf(
                PlaybackException("x", error, PlaybackException.ERROR_CODE_IO_UNSPECIFIED), offlineOnly, online,
            )
        val spec = DataSpec(android.net.Uri.EMPTY)
        fun status(code: Int) = HttpDataSource.InvalidResponseCodeException(code, null, null, emptyMap(), spec, ByteArray(0))
        assertEquals(PlaybackFailure.SERVER, cause(status(503)))
        assertEquals(PlaybackFailure.NO_SERVER, cause(status(401)))
        assertEquals(PlaybackFailure.LOAD, cause(status(500)))
        assertEquals(PlaybackFailure.SERVER, cause(IOException("x")))
        assertEquals(PlaybackFailure.OFFLINE, cause(IOException("x"), online = false))
        assertEquals(PlaybackFailure.NO_SERVER, cause(IOException("x", FfiException.NotConfigured("navidrome"))))
        assertEquals(PlaybackFailure.OFFLINE_ONLY, cause(OfflineTrackUnavailableException("x"), offlineOnly = true))
        assertEquals(PlaybackFailure.LOAD, cause(OfflineTrackUnavailableException("x")))
        assertEquals(
            PlaybackFailure.LOAD,
            playbackFailureOf(
                PlaybackException("x", null, PlaybackException.ERROR_CODE_DECODING_FAILED), false, true,
            ),
        )
    }
}
