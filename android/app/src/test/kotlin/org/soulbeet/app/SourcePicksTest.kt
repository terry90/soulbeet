package org.soulbeet.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiAcquireChoiceCandidate
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickMissing
import org.soulbeet.core.FfiPickQueued
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.FfiPickTarget

@OptIn(ExperimentalCoroutinesApi::class)
class SourcePicksTest {
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val pages get() = core.picks.opened
    private val queued = mutableListOf<Pair<String, FfiPickQueued>>()
    private val driftwood = SourcePickFor("driftwood", driftwoodCodes)
    private val glass = SourcePickFor("glass", FfiPickTarget.Album("", "Glass Atlas", "Static Harbor"))

    private val found = FfiAcquireChoiceCandidate(
        "prism", "g", "Driftwood Codes", "Static Harbor", "slskd", 3u, 3u, 1uL, "FLAC", 0.7, emptyList(),
    )
    private val fallback =
        driftwood.copy(reason = FfiManualReason.NoConfidentMatch, searchId = "s", earlier = listOf(found))

    private fun test(body: suspend TestScope.(SourcePicks) -> Unit) = runTest(StandardTestDispatcher()) {
        body(SourcePicks(CoroutineScope(coroutineContext)) { of, songs -> queued += of.key to songs })
    }

    @Test
    fun `a page that was put away comes back with its ticks`() = test { picks ->
        picks.open(core, driftwood)
        val ticked = pickView(listOf(pickCard(songs = pickSongs(FfiPickSongState.TICKED))))
        pages[0].shows(ticked)
        runCurrent()
        assertEquals(ticked, picks.shown.value?.view)

        picks.hide()
        assertNull(picks.shown.value)
        picks.open(core, driftwood)
        assertEquals(1, pages.size)
        assertEquals(ticked, picks.shown.value?.view)
        // One of its songs may have failed since.
        assertEquals(listOf("put away", "opened again"), pages[0].asked)
        picks.open(core, glass)
        assertEquals("put away", pages[0].asked.last())
        assertEquals(emptyList<String>(), pages[1].asked)
    }

    @Test
    fun `a page closes with a message once every song is queued`() = test { picks ->
        picks.open(core, driftwood)
        pages[0].answers(pickView(), allQueued)
        runCurrent()
        assertNull(picks.shown.value)
        assertFalse("a last tap would crash", pages[0].isClosed)
        advanceUntilIdle()
        assertTrue(pages[0].isClosed)
        assertEquals(PickNotice.Queued(allQueued), picks.notice.value)
        assertEquals(listOf("driftwood" to allQueued), queued)

        picks.open(core, driftwood)
        assertNull(picks.notice.value)
        assertEquals(2, pages.size)
    }

    @Test
    fun `a page that stays keeps its sources once every song is queued`() = test { _ ->
        var isInSight = true
        val picks = SourcePicks(this, stays = true, isInSight = { isInSight }) { of, songs -> queued += of.key to songs }
        picks.open(core, driftwood)
        pages[0].answers(oneNotShared, allQueued)
        runCurrent()
        assertEquals(oneNotShared, picks.shown.value?.view)
        assertEquals(PickNotice.Queued(allQueued), picks.notice.value)
        assertEquals(listOf("driftwood" to allQueued), queued)

        isInSight = false
        pages[0].answers(oneNotShared)
        runCurrent()
        assertTrue("open, but in another tab", picks.notice.value is PickNotice.Missing)
        picks.cameIntoSight()
        assertNull(picks.notice.value)
    }

    @Test
    fun `a song without a source stays on the page and gives no message`() = test { picks ->
        picks.open(core, driftwood)
        pages[0].answers(oneNotShared)
        runCurrent()
        assertEquals(oneNotShared, picks.shown.value?.view)
        assertNull(picks.notice.value)
        assertTrue(queued.isEmpty())
    }

    @Test
    fun `an answer after the page was put away gives a message, and the result stays`() = test { picks ->
        picks.open(core, driftwood)
        pages[0].shows(pickView(sending = true))
        picks.hide()
        // The other album does not take the songs under way with it.
        picks.open(core, glass)
        picks.hide()
        advanceUntilIdle()
        assertFalse(pages[0].isClosed)

        pages[0].answers(oneNotShared)
        runCurrent()
        assertTrue(picks.notice.value is PickNotice.Missing)
        assertNull(picks.shown.value)
        // Another page does not say it.
        picks.open(core, glass)
        assertTrue(picks.notice.value is PickNotice.Missing)
        picks.open(core, driftwood)
        assertEquals(oneNotShared, picks.shown.value?.view)
        assertNull(picks.notice.value)
    }

    @Test
    fun `a page that waits for another source comes back as it was`() = test { picks ->
        val ticks = listOf(
            oneNotShared.copy(otherSource = FfiPickMissing("Rust and Salt", 1u, 2u), bar = pickView().bar),
            oneNotShared.copy(bar = FfiPickBar.Choose(1u, listOf("Internet Archive"), false, false)),
        )
        for (left in ticks) {
            picks.open(core, driftwood)
            pages.last().shows(left)
            runCurrent()
            picks.hide()
            picks.open(core, glass)
            picks.hide()
            // The server gave up on the same album and offers what it found.
            picks.open(core, driftwood.copy(reason = FfiManualReason.NoConfidentMatch), byItself = true)
            advanceUntilIdle()
            assertEquals(left, picks.shown.value?.view)
            assertFalse(pages.first { it.target == driftwoodCodes }.isClosed)
            picks.clear()
            pages.clear()
        }
    }

    @Test
    fun `a page another one sent the last song of shows it, and stays`() = test { picks ->
        picks.open(core, driftwood)
        pages[0].answers(oneNotShared)
        runCurrent()
        picks.open(core, glass)
        val done = pickView(listOf(pickCard(songs = pickSongs(FfiPickSongState.QUEUED))), hasOpenSongs = true)
        pages[0].shows(done)
        runCurrent()
        assertEquals(glass, picks.shown.value?.of)
        assertNull(picks.notice.value)
        picks.open(core, driftwood)
        assertEquals(done, picks.shown.value?.view)
    }

    @Test
    fun `without the app every page is closed at once`() = runTest {
        val app = CoroutineScope(coroutineContext + Job())
        val picks = SourcePicks(app) { _, _ -> }
        picks.open(core, driftwood)
        picks.open(core, glass)
        app.cancel()
        picks.clear()
        assertTrue(pages.last().isClosed)
    }

    @Test
    fun `another album lets go of a page nothing was sent from`() = test { picks ->
        picks.open(core, driftwood)
        picks.open(core, glass)
        advanceUntilIdle()
        assertTrue(pages[0].isClosed)
        // What it still says is of no interest.
        pages[0].shows(oneNotShared)
        runCurrent()
        assertEquals(glass, picks.shown.value?.of)
    }

    @Test
    fun `a page that opens by itself starts anew, but not over one in sight`() = test { picks ->
        picks.open(core, driftwood)
        picks.open(core, fallback, byItself = true)
        assertEquals(1, pages.size)
        assertEquals(driftwood, picks.shown.value?.of)

        picks.hide()
        picks.open(core, fallback, byItself = true)
        advanceUntilIdle()
        assertEquals(2, pages.size)
        assertTrue(pages[0].isClosed)
        assertEquals(fallback, picks.shown.value?.of)
        assertEquals("s", pages[1].found?.searchId)
        assertEquals(listOf(found), pages[1].found?.candidates)
    }

    @Test
    fun `a page the listener opens for given sources shows them, one that opens by itself stays`() = test { picks ->
        picks.open(core, driftwood)
        pages[0].answers(oneNotShared)
        runCurrent()
        picks.hide()
        picks.open(core, fallback, byItself = true)
        assertEquals(listOf("put away", "opened again"), pages[0].asked)
        assertEquals(driftwood, picks.shown.value?.of)
        picks.hide()
        picks.open(core, fallback)
        assertEquals("opened again for s", pages[0].asked.last())
        assertEquals(fallback, picks.shown.value?.of)
        assertEquals(1, pages.size)
    }

    @Test
    fun `signing out forgets every page and message`() = test { picks ->
        picks.open(core, driftwood)
        pages[0].answers(oneNotShared)
        runCurrent()
        picks.open(core, glass)
        pages[1].answers(pickView(), allQueued)
        runCurrent()
        assertNotNull(picks.notice.value)

        picks.clear()
        advanceUntilIdle()
        assertTrue(pages.all { it.isClosed })
        assertNull(picks.shown.value)
        assertNull(picks.notice.value)
    }

    @Test
    fun `the album and the song say that they are downloading`() {
        val album = AppUiState().downloading(driftwood, allQueued).albumDownloadStates["driftwood"]
        album as AlbumDownloadState.InFlight
        assertEquals(setOf("t1", "t2", "t3"), album.trackedTransferKeys)

        val song = SourcePickFor("song", FfiPickTarget.Song("Rust and Salt", "Static Harbor", null, "mbid", 245u, null, null, null))
        val track = AppUiState().downloading(song, allQueued).trackAcquireStates["song"]
        track as TrackAcquireState.InFlight
        assertEquals("Rust and Salt", track.title)
        assertEquals(245L, track.durationSecs)
    }
}
