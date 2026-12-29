package org.soulbeet.media

import android.content.Context
import android.os.Bundle
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder
import androidx.media3.session.MediaController
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessResponse
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.SoulbeetCoreProvider

/** The queue that waits behind New picks, as in docs/discovery.md, with the real service and a real file. */
@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NewPicksPlaybackTest {
    private val repository = SoulbeetMediaRepository.shared

    /** A controller in front of the service, like the phone, the lock screen or a car. */
    private inner class Listener(val service: SoulbeetMediaLibraryService, val controller: MediaController, val core: FakeCoreClient) {
        val exo: ExoPlayer = SoulbeetMediaLibraryService::class.java.getDeclaredField("player")
            .apply { isAccessible = true }.get(service) as ExoPlayer

        /** `a *b c paused at 61` or `x *y plays`, because here a song plays as fast as it is read. */
        val queue: String
            get() {
                val ids = (0 until exo.mediaItemCount).map { AutoBrowseTree.resolveTrackId(exo.getMediaItemAt(it)) }
                val songs = ids.mapIndexed { index, id -> if (index == exo.currentMediaItemIndex) "*$id" else id }
                val state = if (exo.playWhenReady) "plays" else "paused at ${exo.currentPosition / 1000}"
                return (songs + state).joinToString(" ")
            }

        fun until(what: String, condition: () -> Boolean) {
            val end = System.nanoTime() + Duration.ofSeconds(30).toNanos()
            while (System.nanoTime() < end) {
                shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(5))
                if (condition()) return
                Thread.sleep(5)
            }
            throw AssertionError("$what: $queue, state ${exo.playbackState}, ${exo.playerError}")
        }

        fun shows(expected: String, what: String = "") {
            until("$what $expected") { queue == expected }
            // Nothing that is still on its way changes it.
            repeat(20) {
                shadowOf(Looper.getMainLooper()).idle()
                Thread.sleep(2)
            }
            assertEquals(expected, queue)
        }

        fun play(items: List<MediaItem>, at: Int = 0) {
            controller.setMediaItems(items, at, 0L)
            controller.prepare()
            controller.play()
        }

        fun songs(ids: String, newPicks: Boolean = false) = ids.split(' ').map {
            AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack(it), "org.soulbeet.art", isNewPick = newPicks)
        }

        fun picks(ids: String = "x y", at: Int = 0) {
            play(songs(ids, newPicks = true), at)
            val expected = ids.split(' ').mapIndexed { index, id -> if (index == at) "*$id" else id }.joinToString(" ")
            until("the picks play") { queue.startsWith(expected) && exo.playbackState == Player.STATE_READY }
        }

        fun atTheEnd() = controller.seekTo(DURATION_MS - 50L)

        fun add(ids: String) {
            val before = exo.mediaItemCount
            controller.addMediaItems(songs(ids))
            until("$ids are added") { exo.mediaItemCount > before }
        }

        /** Nothing was there before the first pick. */
        fun forgetTheQueue() {
            controller.clearMediaItems()
            until("empty") { exo.mediaItemCount == 0 }
        }

        fun cut(trackId: String, key: String? = "removal:$trackId") = send(
            AutoCustomActions.COMMAND_CUT_QUEUE,
            AutoBrowseTree.EXTRA_TRACK_ID to trackId,
            AutoCustomActions.EXTRA_CUT_KEY to key,
        )

        fun send(command: SessionCommand, vararg texts: Pair<String, String?>, more: Bundle.() -> Unit = {}) {
            val args = Bundle().apply {
                for ((name, text) in texts) putString(name, text)
                more()
            }
            val result = controller.sendCustomCommand(command, args)
            until(command.customAction) { result.isDone }
            assertEquals(command.customAction, SessionResult.RESULT_SUCCESS, result.get().resultCode)
        }

        /** Presses the button that a car shows for the song that plays. */
        fun pressInTheCar(action: String) {
            fun command() = controller.customLayout.firstNotNullOfOrNull { button ->
                button.sessionCommand?.takeIf { it.customAction.startsWith(action) }
            }
            until("$action is offered") { command() != null }
            send(checkNotNull(command()))
        }

        fun canGoOn(): Boolean {
            shadowOf(Looper.getMainLooper()).idle()
            return controller.isCommandAvailable(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM) &&
                controller.isCommandAvailable(Player.COMMAND_SEEK_TO_NEXT)
        }
    }

    /** a, b and c stand on b at 61 seconds, or what [prepare] says was saved. */
    private fun listening(prepare: FakeCoreClient.() -> Unit = {}, check: Listener.() -> Unit) {
        val core = FakeCoreClient().apply {
            for (id in SONGS) tracksById[id] = FakeCoreClient.sampleTrack(id, durationSecs = DURATION_MS / 1000)
            val file = song()
            playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(file.path, "wav", null) }
            childrenByParent[AutoBrowseTree.FOR_YOU_TRIAGE] = listOf("x", "y").map {
                FakeCoreClient.browseNode("track:$it", it, FfiAutoNodeKind.TRACK)
            }
            prepare()
        }
        repository.reset()
        SoulbeetCoreProvider.install(core)
        val built = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val caller = MediaSession.ControllerInfo.createTestOnlyControllerInfo(context.packageName, 1, 1, 1, 1, true, Bundle.EMPTY)
        val session = requireNotNull(built.get().onGetSession(caller))
        val connecting = MediaController.Builder(context, session.token).buildAsync()
        try {
            repeat(200) {
                shadowOf(Looper.getMainLooper()).idle()
                if (!connecting.isDone) Thread.sleep(5)
            }
            val listener = Listener(built.get(), connecting.get(), core)
            if (core.persistedSession == null) {
                listener.controller.setMediaItems(listener.songs("a b c"), 1, 61_000L)
            } else {
                listener.send(SessionCommand(SoulbeetMediaLibraryService.ACTION_RESTORE_PHONE_QUEUE, Bundle.EMPTY))
            }
            listener.controller.prepare()
            listener.until("the queue is ready") { listener.exo.playbackState == Player.STATE_READY }
            listener.check()
        } finally {
            MediaController.releaseFuture(connecting)
            built.destroy()
            runBlocking { PlaybackSessionStore.awaitPendingSave() }
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
    }

    private fun suggestion(id: String) = FfiEndlessTrack(
        songId = id, title = id, artist = id, album = null, albumId = null, coverArtId = null, duration = 90L,
        rating = 0u, starred = false, isDiscovery = false, reasonLabel = "", rgTrackGain = null,
        rgAlbumGain = null, rgTrackPeak = null, rgAlbumPeak = null, score = 1f,
    )

    // --- It comes back paused when no pick is left to play ---

    @Test
    fun afterTheLastPickTheQueueComesBackPaused() = listening {
        val asked = core.endlessNextScopes.size
        picks()
        assertTrue(repository.playbackState.value.queueWaits)
        atTheEnd()
        until("y plays") { queue.startsWith("x *y") }
        assertEquals("Endless waits as well", asked, core.endlessNextScopes.size)
        atTheEnd()
        shows("a *b c paused at 61")
        assertFalse(repository.playbackState.value.queueWaits)
    }

    @Test
    fun theSleepTimerAtTheEndOfTheLastPickBringsTheQueueBackPaused() = listening {
        picks("x")
        send(AutoCustomActions.COMMAND_SET_SLEEP_TIMER) {
            putBoolean(AutoCustomActions.EXTRA_SLEEP_END_OF_TRACK, true)
        }
        atTheEnd()
        shows("a *b c paused at 61")
        assertFalse("the timer is over", repository.playbackState.value.sleepTimer.isActive)
    }

    @Test
    fun nextOnTheLastPickIsOfferedAndBringsTheQueueBack() {
        val presses = listOf<Pair<String, Listener.() -> Unit>>(
            "the phone" to { controller.seekToNextMediaItem() },
            "the lock screen" to { controller.seekToNext() },
            "Skip in the car" to { pressInTheCar(AutoCustomActions.ACTION_SKIP_DISCOVERY) },
        )
        for ((place, press) in presses) listening({ tracksById["y"] = FakeCoreClient.sampleTrack("y", isDiscovery = true) }) {
            picks(at = 1)
            assertTrue("$place offers it", canGoOn())
            press()
            shows("a *b c paused at 61", place)
            controller.seekTo(2, 0L)
            shows("a b *c paused at 0")
            assertFalse("nothing waits any more", canGoOn())
        }
    }

    @Test
    fun droppingTheLastPickToPlayBringsTheQueueBack() {
        listening {
            picks("x y z", at = 2)
            cut("z")
            shows("a *b c paused at 61")
        }
        listening {
            controller.shuffleModeEnabled = true
            until("shuffled") { exo.shuffleModeEnabled }
            exo.setShuffleOrder(DefaultShuffleOrder(intArrayOf(1, 2, 0), 7))
            picks("x y z")
            exo.setShuffleOrder(DefaultShuffleOrder(intArrayOf(1, 2, 0), 7))
            cut("x")
            shows("a *b c paused at 61")
            assertEquals(listOf(1, 2, 0), repository.playbackState.value.shuffleOrder)
        }
        listening({
            val song = playbackSourceHandler
            val text = File.createTempFile("text", ".wav").apply { deleteOnExit(); writeText("not a song") }
            playbackSourceHandler = { id, profile ->
                if (id == "y") FfiPlaybackSource.LocalFile(text.path, "wav", null) else song(id, profile)
            }
        }) {
            play(songs("x y", newPicks = true), at = 1)
            until("y did not load") { exo.playbackState == Player.STATE_IDLE && queue.startsWith("x *y") }
            cut("y")
            shows("a *b c paused at 61")
        }
    }

    /** On the lock screen or in the car. */
    private fun dropThere(pick: String, queue: String) = listening({
        tracksById[pick] = FakeCoreClient.sampleTrack(pick, isDiscovery = true)
    }) {
        repository.setLibrarySecondaryAction(LibrarySecondaryAction.DISLIKE_SKIP)
        picks(pick)
        pressInTheCar(AutoCustomActions.ACTION_DROP_DISCOVERY)
        shows(queue)
    }

    @Test
    fun aDropOfTheLastPickOnTheLockScreenBringsTheQueueBack() = dropThere("x", "a *b c paused at 61")

    @Test
    fun aPickDroppedOnTheLockScreenIsMissingInTheQueueThatComesBack() = dropThere("b", "a *c paused at 0")

    @Test
    fun theLastPickStandsPausedAndIsDroppedOnAnotherDevice() = listening {
        picks("x")
        controller.pause()
        until("paused") { !exo.playWhenReady }
        assertTrue(repository.playbackState.value.queueWaits)
        cut("x", key = null)
        shows("a *b c paused at 61")
    }

    @Test
    fun aSongDroppedElsewhereLeavesAPausedQueueAndTheNextOneWaitsInItsPlace() = listening {
        val cases = mapOf("a gone b gone" to "a *b paused at 0", "b gone" to "*b paused at 0", "gone" to "paused at 0")
        for ((ids, left) in cases) {
            play(songs(ids), at = ids.split(' ').indexOf("gone"))
            until("$ids plays") { exo.playbackState == Player.STATE_READY && "*gone" in queue }
            controller.pause()
            until("paused") { !exo.playWhenReady }
            cut("gone", key = null)
            shows(left, ids)
        }
    }

    @Test
    fun noCutIsOpenOnceTheQueueIsBack() = listening {
        picks("x y", at = 1)
        cut("y")
        shows("a *b c paused at 61")
        assertEquals(emptySet<String>(), repository.queueCuts.value)
    }

    @Test
    fun undoOfTheLastPickLeavesTheQueueThatCameBackAsItIs() = listening {
        picks("x")
        cut("x")
        shows("a *b c paused at 61")
        val undo = controller.sendCustomCommand(
            AutoCustomActions.COMMAND_RESTORE_QUEUE_CUT,
            Bundle().apply { putString(AutoCustomActions.EXTRA_CUT_KEY, "removal:x") },
        )
        until("Undo is answered") { undo.isDone }
        assertEquals("nothing is left to bring back", SessionError.ERROR_INVALID_STATE, undo.get().resultCode)
        shows("a *b c paused at 61", "after Undo")
    }

    @Test
    fun aPickThatIsNotTheLastOneIsFollowedByTheNextOne() = listening {
        picks("x y z", at = 1)
        cut("y")
        shows("x *z plays")
        controller.repeatMode = Player.REPEAT_MODE_ALL
        until("repeats") { exo.repeatMode == Player.REPEAT_MODE_ALL }
        cut("z")
        shows("*x plays")
        cut("x")
        shows("a *b c paused at 61")
    }

    @Test
    fun thePickThatPlaysPressedAgainBringsTheQueueBack() = listening {
        picks()
        assertTrue(repository.playbackState.value.pressEndsPreview)
        send(AutoCustomActions.COMMAND_LEAVE_PICKS)
        shows("a *b c paused at 61")
        picks()
        add("n")
        assertFalse("the button says Pause", repository.playbackState.value.pressEndsPreview)
        send(AutoCustomActions.COMMAND_LEAVE_PICKS)
        until("only a pause") { queue.startsWith("*x y n paused") }
    }

    // --- It waits whole ---

    @Test
    fun songsThatAreGoneByThenAreLeftOut() = listening {
        picks("b y", at = 0)
        cut("b", key = null)
        repository.songIsGone("b")
        shows("*y plays")
        atTheEnd()
        shows("a *c paused at 0")
    }

    @Test
    fun aSongWhoseUndoIsStillOpenComesBackWithTheQueue() = listening {
        picks("b")
        cut("b")
        shows("a *b c paused at 61")
        repository.songIsGone("b")
        cut("b", key = null)
        shows("a *c paused at 0")
    }

    @Test
    fun withoutASongLeftNothingComesBackAndEndlessGoesOn() = listening {
        picks("x")
        core.endlessNextHandler = { FfiEndlessResponse(listOf(suggestion("e")), FfiEndlessFeel.BALANCED, false) }
        for (id in listOf("a", "b", "c")) repository.songIsGone(id)
        atTheEnd()
        until("Endless") { queue.startsWith("x *e") }
    }

    @Test
    fun aSecondPickPutsAsideWhatWasAddedToAnEmptyQueue() = listening {
        forgetTheQueue()
        picks("x")
        assertFalse(repository.playbackState.value.queueWaits)
        add("n a")
        controller.pause()
        controller.seekTo(1, 12_000L)
        until("n stands there") { queue == "x *n a paused at 12" }
        picks("y")
        assertTrue(repository.playbackState.value.queueWaits)
        atTheEnd()
        shows("x *n a paused at 12")
    }

    @Test
    fun songsAddedToThePicksJoinTheQueueThatWaits() = listening {
        picks("x")
        add("n b")
        picks("y")
        atTheEnd()
        shows("a *b c n paused at 61")
    }

    @Test
    fun turningEndlessOffDuringPicksKeepsHistoryAndManualAdditions() = listening {
        for (index in listOf(0, 2)) {
            exo.replaceMediaItem(index, AutoBrowseTree.withEndlessFlag(exo.getMediaItemAt(index), true, null))
        }
        picks()
        send(AutoCustomActions.COMMAND_SET_ENDLESS) {
            putBoolean(AutoCustomActions.EXTRA_ENABLED, false)
            putBoolean(AutoCustomActions.EXTRA_PLAYBACK_ONLY, true)
        }
        add("n")
        picks("z")
        send(AutoCustomActions.COMMAND_LEAVE_PICKS)
        assertEquals("a *b n paused at 61", queue)
    }

    @Test
    fun refreshingEndlessDuringPicksPrunesInListeningOrderEvenAfterUndoingClear() = listening {
        for (index in listOf(0, 2)) {
            exo.replaceMediaItem(index, AutoBrowseTree.withEndlessFlag(exo.getMediaItemAt(index), true, null))
        }
        controller.shuffleModeEnabled = true
        until("shuffled") { exo.shuffleModeEnabled }
        exo.setShuffleOrder(DefaultShuffleOrder(intArrayOf(2, 1, 0), 7))
        picks()
        send(AutoCustomActions.COMMAND_CUT_QUEUE, AutoCustomActions.EXTRA_CUT_KEY to "clear") {
            putBoolean(AutoCustomActions.EXTRA_CUT_UP_NEXT, true)
        }
        send(AutoCustomActions.COMMAND_REFRESH_ENDLESS)
        send(AutoCustomActions.COMMAND_RESTORE_QUEUE_CUT, AutoCustomActions.EXTRA_CUT_KEY to "clear")
        send(AutoCustomActions.COMMAND_LEAVE_PICKS)
        assertEquals("*b c paused at 61", queue)
        assertEquals(listOf(1, 0), repository.playbackState.value.shuffleOrder)
    }

    @Test
    fun whatEndlessPutBehindAPickDoesNotWait() = listening({
        endlessNextHandler = { FfiEndlessResponse(listOf(suggestion("e")), FfiEndlessFeel.BALANCED, false) }
    }) {
        forgetTheQueue()
        picks("x")
        until("Endless") { queue.startsWith("*x e") }
        picks("y")
        assertFalse(repository.playbackState.value.queueWaits)
    }

    @Test
    fun picksOfYesterdayAreNotTheQueueFromBefore() {
        lateinit var yesterday: FakeCoreClient
        listening {
            yesterday = core
            picks()
            controller.pause()
            until("paused") { !exo.playWhenReady }
        }
        listening({ persistedSession = yesterday.persistedSession }) {
            until("restored") { queue.startsWith("*x y paused") }
            picks("z")
            assertFalse(repository.playbackState.value.queueWaits)
        }
    }

    // --- Anything newer wins, then Endless goes on ---

    @Test
    fun anythingNewerWinsAndEndlessGoesOn() {
        fun newer(what: String, expected: String, start: Listener.() -> Unit) = listening(
            { startRadioHandler = { _, _, _ -> listOf(suggestion("r")) } },
        ) {
            picks("x")
            assertTrue(repository.playbackState.value.queueWaits)
            val asked = core.endlessNextScopes.size
            start()
            until(what) { queue.startsWith(expected) }
            assertFalse(what, repository.playbackState.value.queueWaits)
            // Endless looks for more when the last song starts.
            if (exo.hasNextMediaItem()) controller.seekToNextMediaItem()
            until("$what, then Endless") { core.endlessNextScopes.size > asked }
        }
        newer("another play", "*n") { play(songs("n")) }
        newer("Track Radio", "*x r") {
            send(AutoCustomActions.COMMAND_START_RADIO, AutoBrowseTree.EXTRA_TRACK_ID to "x")
        }
        newer("what comes next is replaced", "*x n") {
            send(AutoCustomActions.COMMAND_REPLACE_UPCOMING) {
                val items = ArrayList(songs("n").map { it.toBundleIncludeLocalConfiguration() })
                putParcelableArrayList(AutoCustomActions.EXTRA_MEDIA_ITEMS, items)
            }
        }
    }

    @Test
    fun clearEndsTheWaitAndItsUndoBringsItBack() = listening {
        picks()
        fun clear() = send(AutoCustomActions.COMMAND_CUT_QUEUE, AutoCustomActions.EXTRA_CUT_KEY to "clear") {
            putBoolean(AutoCustomActions.EXTRA_CUT_UP_NEXT, true)
        }
        clear()
        shows("*x plays")
        assertFalse(repository.playbackState.value.queueWaits)
        send(AutoCustomActions.COMMAND_RESTORE_QUEUE_CUT, AutoCustomActions.EXTRA_CUT_KEY to "clear")
        shows("*x y plays")
        assertTrue(repository.playbackState.value.queueWaits)

        clear()
        atTheEnd()
        until("x ended") { exo.playbackState == Player.STATE_ENDED }
        assertTrue(queue, queue.startsWith("*x"))
        picks("z")
        assertFalse("nor behind the next picks", repository.playbackState.value.queueWaits)
    }

    @Test
    fun signingOutForgetsTheQueueThatWaits() = listening {
        picks()
        controller.stop()
        controller.clearMediaItems()
        until("empty") { exo.mediaItemCount == 0 }
        assertFalse(repository.playbackState.value.queueWaits)
    }

    @Test
    fun theQueueWaitsWhileANewerOneIsLookedUp() = listening {
        for (found in listOf(false, true)) {
            picks("x")
            val lookUp = CompletableDeferred<Unit>()
            CoroutineScope(Dispatchers.Main.immediate).launch(start = CoroutineStart.UNDISPATCHED) {
                repository.whileQueueComes {
                    lookUp.await()
                    if (found) play(songs("n"))
                }
            }
            atTheEnd()
            until("x ended") { exo.playbackState == Player.STATE_ENDED }
            shows("*x plays")
            lookUp.complete(Unit)
            if (found) until("the newer one") { queue.startsWith("*n") } else shows("a *b c paused at 61")
        }
        assertFalse(repository.playbackState.value.queueWaits)
    }

    // --- It belongs to the device it was put aside on ---

    @Test
    fun theQueueWaitsUntilNoOtherDeviceIsControlled() = listening {
        picks()
        repository.setRemoteControlling(true)
        exo.seekTo(1, 0L)
        cut("y")
        shows("*x paused at 0")
        assertTrue(repository.playbackState.value.queueWaits)
        assertFalse("Next belongs to the other device", canGoOn())
        repository.setRemoteControlling(false)
        shows("a *b c paused at 61")
    }

    // --- New picks started in the car put the queue aside too ---

    @Test
    fun picksFromTheCarHaveTheQueueBehindThem() {
        val starts = listOf("for_you:triage", "ctx:for_you:triage|track:x", "for_you:triage")
        listening {
            for (id in starts) {
                val row = MediaItem.Builder().setMediaId(id)
                    .setMediaMetadata(songs("x").single().mediaMetadata.buildUpon().setTitle("Neue Tipps").setExtras(null).build())
                    .build()
                controller.setMediaItem(row)
                controller.prepare()
                controller.play()
                // The controller shows the single car row until the service expands it.
                until("$id starts x and offers y") {
                    queue == "*x y plays" && exo.playbackState == Player.STATE_READY &&
                        controller.mediaItemCount == 2 && controller.currentMediaItemIndex == 0 &&
                        controller.isCommandAvailable(Player.COMMAND_SEEK_TO_MEDIA_ITEM)
                }
                assertTrue("$id: the queue waits", repository.playbackState.value.queueWaits)

                // Leave x each time so the previous start cannot satisfy the next wait.
                controller.seekTo(1, 0L)
                until("$id plays y and accepts a seek") {
                    queue == "x *y plays" && exo.playbackState == Player.STATE_READY &&
                        controller.currentMediaItemIndex == 1 &&
                        controller.isCommandAvailable(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM)
                }
            }
            atTheEnd()
            shows("a *b c paused at 61")
        }
    }

    private companion object {
        const val DURATION_MS = 36_000_000L
        val SONGS = listOf("a", "b", "c", "x", "y", "z", "n", "r", "e", "gone")

        /** Ten hours of silence without a byte on the disk, so that no song ends before a test wants it. */
        fun song(): File = File.createTempFile("song", ".wav").apply {
            deleteOnExit()
            val rate = 8_000
            val size = (DURATION_MS / 1000).toInt() * rate * 2
            val head = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
            head.put("RIFF".toByteArray()).putInt(36 + size).put("WAVEfmt ".toByteArray()).putInt(16)
            head.putShort(1).putShort(1).putInt(rate).putInt(rate * 2).putShort(2).putShort(16)
            head.put("data".toByteArray()).putInt(size)
            RandomAccessFile(this, "rw").use {
                it.write(head.array())
                it.setLength(44L + size)
            }
        }
    }
}
