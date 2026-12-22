package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiTrackPage
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.corebindings.CoreClient

/** The library answers when a test lets it, in any order. */
@OptIn(ExperimentalCoroutinesApi::class)
class LibraryTracksTest {
    private class Request(
        val text: String?,
        val sort: FfiTrackSort,
        val ascending: Boolean,
        val limit: Int,
        val offset: Int,
    ) {
        val answer = CompletableDeferred<FfiTrackPage>()

        fun songs(ids: List<String>, total: Int = ids.size) =
            answer.complete(FfiTrackPage(ids.map { sampleTrack(it, "Song $it", "Marrow Choir") }, total.toULong()))

        fun fail() = answer.completeExceptionally(IllegalStateException("no answer"))
    }

    private val dispatcher = StandardTestDispatcher()
    private val state = MutableStateFlow(AppUiState(libraryCategory = LibraryCategory.TRACKS))
    private val requests = mutableListOf<Request>()
    private val played = mutableListOf<Triple<List<String>, LibraryTracksQueue, Boolean>>()
    private var syncs = 0
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override suspend fun listTracks(
            query: String?, sort: FfiTrackSort, ascending: Boolean, offlineOnly: Boolean,
            starredOnly: Boolean, limit: UInt, offset: UInt,
        ): FfiTrackPage {
            val request = Request(query, sort, ascending, limit.toInt(), offset.toInt())
            requests += request
            return request.answer.await()
        }
    }

    private fun test(run: suspend TestScope.(LibraryTracksController) -> Unit) = runTest(dispatcher) {
        val list = LibraryTracksController(
            scope = backgroundScope,
            dispatcher = { dispatcher },
            coreProvider = { core },
            state = state,
            play = { tracks, queue, cutShort -> played += Triple(tracks.map { it.id }, queue, cutShort) },
            sync = { syncs++ },
            now = { 1_000L + requests.size },
        )
        run(list)
    }

    private val shown get() = state.value.libraryTracks.map { it.id }
    private val status get() = state.value.libraryTracksStatus
    private val settled get() = state.value.libraryTracksSettled

    private fun TestScope.answer(songs: List<String>, total: Int = songs.size) {
        requests.last().songs(songs, total)
        runCurrent()
    }

    private fun TestScope.open(list: LibraryTracksController, songs: List<String>, total: Int = songs.size) {
        list.open()
        runCurrent()
        answer(songs, total)
    }

    private fun TestScope.type(list: LibraryTracksController, text: String) {
        list.type(text)
        advanceTimeBy(201)
        runCurrent()
    }

    private val four = listOf("kiln", "moth", "salt", "wren")

    @Test
    fun nothingPlaysFromTheFirstLetterUntilTheAnswerIsThere() = test { list ->
        open(list, four)
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals(1, played.size)

        list.type("a")
        assertEquals("before the request is even sent", 1, requests.size)
        list.play(LibraryTracksQueue.PLAY_ALL)
        list.play(LibraryTracksQueue.SHUFFLE)
        type(list, "adagio")
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals(four, shown)
        assertEquals(listOf(null, "adagio"), requests.map { it.text })

        answer(emptyList())
        assertTrue(settled)
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals("no songs, nothing to play", 1, played.size)

        list.type("")
        runCurrent()
        answer(four)
        assertEquals(four, shown)
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals(2, played.size)
    }

    @Test
    fun aSlowFirstAnswerNeverReplacesAFastSecondOne() = test { list ->
        open(list, four)
        type(list, "moth")
        val slow = requests.last()
        type(list, "wren")
        answer(listOf("wren"))
        slow.songs(listOf("moth"))
        runCurrent()
        assertEquals(listOf("wren"), shown)
        assertTrue(settled)
    }

    @Test
    fun goingBackToWhatIsShownNeedsNoRequestAndDropsTheOneUnderWay() = test { list ->
        open(list, four)
        type(list, "moth")
        list.type("")
        runCurrent()
        assertTrue(settled)
        assertFalse(status.loading)
        assertEquals(2, requests.size)
        requests.last().songs(listOf("moth"))
        runCurrent()
        assertEquals(four, shown)
    }

    @Test
    fun spacesAroundTheWordsAreNoOtherSearch() = test { list ->
        open(list, four)
        type(list, " ")
        assertTrue(settled)
        assertEquals(1, requests.size)
    }

    @Test
    fun sortAndDirectionHoldTheListToo() = test { list ->
        open(list, four)
        list.sortBy(FfiTrackSort.YEAR)
        list.play(LibraryTracksQueue.PLAY_ALL)
        runCurrent()
        val byYear = requests.last()
        assertEquals(FfiTrackSort.YEAR to false, byYear.sort to byYear.ascending)
        list.reverse()
        list.play(LibraryTracksQueue.PLAY_ALL)
        runCurrent()
        byYear.songs(four.reversed())
        runCurrent()
        assertFalse(settled)
        assertEquals(emptyList<Any>(), played)
        answer(listOf("wren", "kiln", "moth", "salt"))
        assertEquals(listOf("wren", "kiln", "moth", "salt"), shown)
        assertTrue(settled)
    }

    @Test
    fun aFailedSearchKeepsTheOldSongsAndNothingPlaysThem() = test { list ->
        open(list, four)
        type(list, "adagio")
        requests.last().fail()
        runCurrent()
        assertTrue(status.failed)
        assertEquals(four, shown)
        list.play(LibraryTracksQueue.PLAY_ALL)
        list.loadMore()
        assertEquals(emptyList<Any>(), played)

        list.retry()
        runCurrent()
        assertFalse(status.failed)
        assertEquals("adagio", requests.last().text)
        answer(listOf("kiln"))
        assertEquals(listOf("kiln"), shown)
    }

    @Test
    fun aFailedFirstLoadIsNoEmptyLibrary() = test { list ->
        list.open()
        runCurrent()
        requests.last().fail()
        runCurrent()
        assertTrue(status.failed)
        assertNull(status.shown)
        list.retry()
        runCurrent()
        assertTrue(status.retrying)
        answer(four)
        assertFalse(status.retrying)
        assertEquals(four, shown)
    }

    @Test
    fun aFailedRefreshKeepsTheSongsAndTheyStillPlay() = test { list ->
        open(list, four)
        list.reload()
        assertTrue("the same question needs no new answer", settled)

        refresh(list) { fail() }
        assertTrue(status.failed)
        assertTrue(settled)
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals(four, played.single().first)

        list.retry()
        runCurrent()
        answer(four + "yarrow")
        assertFalse(status.failed)
        assertEquals(four + "yarrow", shown)
        assertEquals("this phone had no answer, not the server", 0, syncs)
    }

    @Test
    fun aFailedSyncStaysInTheLineWithTheTimeOfTheLastOne() = test { list ->
        open(list, four)
        assertNull("never heard from the server", status.syncedAtMs)
        list.synced()
        val synced = status.syncedAtMs!!
        refresh(list) { songs(four + "yarrow") }
        assertEquals("a read of this phone is no news of the server", synced, status.syncedAtMs)

        assertTrue(list.syncFailed())
        assertTrue(status.syncFailed)
        refresh(list) { songs(four) }
        assertTrue("a heart does not hide it", status.syncFailed)
        assertEquals(synced, status.syncedAtMs)
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals(four, played.single().first)

        list.retry()
        assertEquals("asks the server again", 1, syncs)
        assertTrue("until it is really asked", status.syncFailed)
        list.syncStarted()
        assertFalse(status.syncFailed)

        refresh(list) { fail() }
        list.syncStarted()
        assertTrue("a read of this phone that failed is still told", status.failed)
        list.syncFailed()
        list.syncStarted()
        assertFalse("Retry asks for both", status.failed || status.syncFailed)
        list.syncFailed()
        type(list, "moth")
        assertFalse("another question, another line", status.syncFailed)
        assertFalse("the line says that it searches", list.syncFailed())
        answer(listOf("moth"))
        assertEquals(synced, status.syncedAtMs)
    }

    @Test
    fun retryWhileMoreSongsLoadLeavesNothingStuck() = test { list ->
        val first = (0 until 100).map { "s$it" }
        open(list, first, total = 150)
        refresh(list) { fail() }
        list.loadMore()
        runCurrent()
        list.retry()
        runCurrent()
        answer(first, total = 150)
        assertFalse(status.failed)
        assertFalse(status.loadingMore)
        list.loadMore()
        runCurrent()
        assertEquals(100, requests.last().offset)
        answer((100 until 150).map { "s$it" }, total = 150)
        assertEquals(150, shown.size)
    }

    @Test
    fun aChangeInTheLibraryIsReadOnceTheListIsFreeAgain() = test { list ->
        open(list, four)
        type(list, "moth")
        assertNull(list.reread(core))
        list.type("")
        runCurrent()
        answer(four + "yarrow")
        assertEquals("back at the songs of before the change", four + "yarrow", shown)
        assertEquals(3, requests.size)

        // Typed and taken back while the songs were being read again.
        refresh(list) {
            list.type("m")
            list.type("")
            songs(listOf("old"))
        }
        answer(four)
        assertEquals(four, shown)

        val first = (0 until 100).map { "s$it" }
        type(list, "s")
        answer(first, total = 150)
        list.loadMore()
        runCurrent()
        assertNull(list.reread(core))
        answer((100 until 150).map { "s$it" }, total = 150)
        assertEquals("the first songs again, with all that are shown", 0 to 150, requests.last().run { offset to limit })
        answer(first, total = 100)
        assertEquals(first, shown)
        val asked = requests.size
        runCurrent()
        assertEquals("once", asked, requests.size)
    }

    @Test
    fun aRefreshThatComesAfterANewSearchIsDropped() = test { list ->
        open(list, four)
        refresh(list) {
            list.type("moth")
            songs(listOf("old"))
        }
        assertEquals(four, shown)
        assertFalse(settled)
        advanceTimeBy(201)
        runCurrent()
        answer(listOf("moth"))
        assertEquals(listOf("moth"), shown)
    }

    /** As the view model does after the library changed. */
    private fun TestScope.refresh(list: LibraryTracksController, answer: Request.() -> Unit) {
        val reread = backgroundScope.async { list.reread(core) }
        runCurrent()
        requests.last().answer()
        runCurrent()
        val result = reread.getCompleted()
        state.update { list.apply(it, result) }
    }

    @Test
    fun aLateSecondPageIsDroppedWithItsQuestion() = test { list ->
        val first = (0 until 100).map { "s$it" }
        open(list, first, total = 150)
        list.loadMore()
        list.loadMore()
        runCurrent()
        assertEquals(listOf(0, 100), requests.map { it.offset })
        val late = requests.last()
        type(list, "moth")
        answer(listOf("moth"))
        late.songs((100 until 150).map { "s$it" }, total = 150)
        runCurrent()
        assertEquals(listOf("moth"), shown)
    }

    @Test
    fun aFailedPageKeepsTheListAndIsAskedForAgainOnce() = test { list ->
        val first = (0 until 100).map { "s$it" }
        open(list, first, total = 121)
        list.loadMore()
        runCurrent()
        requests.last().fail()
        runCurrent()
        assertTrue(status.moreFailed)
        assertTrue(settled)
        assertEquals(first, shown)

        list.loadMore()
        runCurrent()
        assertEquals(listOf(0, 100, 100), requests.map { it.offset })
        // One song moved onto this page in the meantime.
        answer((99 until 121).map { "s$it" }, total = 121)
        assertEquals((0 until 121).map { "s$it" }, shown)
        assertFalse(status.moreFailed)
        assertFalse(state.value.libraryTracksHasMore)
    }

    @Test
    fun playAllCollectsTheWholeListAndStopsWhenSomethingElseIsAskedFor() = test { list ->
        val all = (0 until 600).map { "s$it" }
        open(list, all.take(100), total = 600)
        list.play(LibraryTracksQueue.SHUFFLE)
        runCurrent()
        assertEquals(LibraryTracksQueue.SHUFFLE, status.preparing)
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals("one press at a time", LibraryTracksQueue.SHUFFLE, status.preparing)
        answer(all.take(500), total = 600)
        answer(all.drop(500), total = 600)
        assertEquals(Triple(all, LibraryTracksQueue.SHUFFLE, false), played.single())
        assertNull(status.preparing)

        list.play(LibraryTracksQueue.PLAY_ALL)
        runCurrent()
        val collecting = requests.last()
        list.type("m")
        assertNull(status.preparing)
        collecting.songs(all.take(500), total = 600)
        runCurrent()
        assertEquals(1, played.size)
    }

    @Test
    fun aQueueThatCannotBeCollectedPlaysTheShownSongsAndSaysSo() = test { list ->
        val first = (0 until 100).map { "s$it" }
        open(list, first, total = 600)
        list.play(LibraryTracksQueue.PLAY_ALL)
        runCurrent()
        requests.last().fail()
        runCurrent()
        assertEquals(Triple(first, LibraryTracksQueue.PLAY_ALL, true), played.single())
    }

    @Test
    fun aQueueForOneDeviceNeverStartsOnAnother() = test { list ->
        open(list, (0 until 100).map { "s$it" }, total = 101)
        list.play(LibraryTracksQueue.PLAY_ALL)
        runCurrent()
        state.update { it.copy(controlledDeviceId = "kitchen") }
        answer((0 until 101).map { "s$it" })
        assertEquals(emptyList<Any>(), played)
        assertNull(status.preparing)
    }

    @Test
    fun signingOutDropsEveryAnswerStillOnItsWay() = test { list ->
        open(list, four)
        type(list, "moth")
        val old = requests.last()
        list.reset()
        state.value = AppUiState(libraryCategory = LibraryCategory.TRACKS)
        old.songs(listOf("moth"))
        runCurrent()
        assertEquals(emptyList<String>(), shown)
        assertNull(status.shown)
    }

    @Test
    fun offlineOnlyAsksAgainAndHoldsTheListMeanwhile() = test { list ->
        open(list, four)
        state.update { it.copy(config = it.config.copy(offlineOnly = true)) }
        list.play(LibraryTracksQueue.PLAY_ALL)
        assertEquals(emptyList<Any>(), played)
        list.reload()
        runCurrent()
        answer(listOf("kiln"))
        assertEquals(listOf("kiln"), shown)
        assertTrue(settled)
    }

    @Test
    fun aQueueOfAnEarlierQuestionNeverStarts() = test { list ->
        open(list, (0 until 100).map { "s$it" }, total = 101)
        list.play(LibraryTracksQueue.PLAY_ALL)
        runCurrent()
        state.update { it.copy(config = it.config.copy(offlineOnly = true)) }
        answer((0 until 101).map { "s$it" })
        assertEquals(emptyList<Any>(), played)
        assertNull(status.preparing)
    }

    @Test
    fun searchOnTheKeyboardAsksOnceAndAtOnce() = test { list ->
        open(list, four)
        list.type("moth")
        list.submit()
        runCurrent()
        assertEquals("moth", requests.last().text)
        list.submit()
        advanceTimeBy(500)
        runCurrent()
        assertEquals(2, requests.size)
        answer(listOf("moth"))
        list.submit()
        runCurrent()
        assertEquals(2, requests.size)
    }
}
