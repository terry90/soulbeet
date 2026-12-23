package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogOutcome
import org.soulbeet.core.FfiCatalogOutcomes
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class CatalogSearchViewModelTest {
    private class Question(val query: String, val provider: String?) {
        val answer = CompletableDeferred<FfiRemoteCatalogResults>()

        fun misses(why: FfiCatalogMiss) = answer.completeExceptionally(why)

        fun finds(vararg albums: FfiOnlineAlbumMatch) {
            val outcome = if (albums.isEmpty()) FfiCatalogOutcome.NOTHING else FfiCatalogOutcome.FOUND
            answer.complete(
                FfiRemoteCatalogResults(
                    query, provider ?: "deezer", false, emptyList(), albums.toList(), emptyList(),
                    FfiCatalogOutcomes(outcome, outcome, outcome, outcome),
                ),
            )
        }
    }

    private val album = FfiOnlineAlbumMatch(
        "deezer:album:1", "Driftwood Codes", "Static Harbor", null, null, null, null, emptyList(), 3u, "deezer",
    )
    private val questions = mutableListOf<Question>()
    private val albumAnswers = ArrayDeque<CompletableDeferred<FfiRemoteAlbumDetail>>()
    private var services = listOf(FfiDirectService("slskd", "Soulseek", false), FfiDirectService("airdcpp", "Direct Connect", true))
    private val stub = ConnectRemoteControlTest.StubCoreClient(emptyMap())
    private val core = object : CoreClient by stub {
        // Answers even when nobody waits for it any more, as the core can.
        override suspend fun searchRemote(query: String, provider: String?, limit: UInt) =
            Question(query, provider).also(questions::add).answer.await()

        override suspend fun getRemoteAlbum(albumId: String) =
            CompletableDeferred<FfiRemoteAlbumDetail>().also(albumAnswers::add).await()

        override suspend fun directSearchServices() = services
    }

    private fun test(body: suspend TestScope.(MainViewModel) -> Unit) = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        SoulbeetCoreProvider.clear()
        val app = ApplicationProvider.getApplicationContext<Application>()
        try {
            val model = MainViewModel(app)
            model.ioDispatcher = dispatcher
            model.uiState.first { !it.isBooting }
            model.coreClientProvider = { core }
            body(model)
        } finally {
            // A search is kept among the recent ones, and a write left halfway blocks every test after this one.
            advanceUntilIdle()
            AppPreferencesStore(app).clearRecentSearches()
            SoulbeetCoreProvider.clear()
            Dispatchers.resetMain()
        }
    }

    private val MainViewModel.end get() = uiState.value.run { catalog.end(searchFilter) }
    private val MainViewModel.albums get() = uiState.value.searchResults?.onlineAlbums.orEmpty()

    private fun TestScope.search(model: MainViewModel, words: String): Question {
        model.submitSearch(words)
        advanceUntilIdle()
        return questions.last()
    }

    @Test
    fun aCatalogThatDidNotAnswerIsNotCalledEmpty() = test { model ->
        search(model, "driftwood").misses(FfiCatalogMiss.TimedOut(false))
        advanceUntilIdle()
        assertEquals(CatalogWhy.Missed(CatalogTrouble.TIMED_OUT), model.end?.why)

        search(model, "codes").finds()
        advanceUntilIdle()
        assertEquals(CatalogWhy.Empty(FfiCatalogOutcome.NOTHING), model.end?.why)
    }

    @Test
    fun tryAgainAsksTheSameOnceAndDownloadsNothing() = test { model ->
        search(model, "driftwood").misses(FfiCatalogMiss.Failed(false))
        advanceUntilIdle()
        repeat(3) { model.askCatalogAgain() }
        model.askMusicBrainzInstead()
        advanceUntilIdle()
        assertEquals(listOf("driftwood" to null, "driftwood" to null), questions.map { it.query to it.provider })
        assertTrue(model.end!!.asking)

        questions.last().misses(FfiCatalogMiss.Failed(false))
        advanceUntilIdle()
        assertFalse(model.end!!.asking)
        model.askMusicBrainzInstead()
        advanceUntilIdle()
        assertEquals("driftwood" to MUSICBRAINZ, questions.last().run { query to provider })
        questions.last().finds(album)
        advanceUntilIdle()
        assertNull(model.end)
        assertEquals(listOf(album), model.albums)
        assertEquals(emptyList<Any>(), stub.picks.opened)
        assertEquals(emptyMap<String, Any>(), model.uiState.value.albumDownloadStates)
    }

    @Test
    fun anOldAnswerNeverLandsOnWhatCameAfterIt() = test { model ->
        val old = search(model, "driftwood")
        search(model, "codes").finds(album)
        advanceUntilIdle()
        old.misses(FfiCatalogMiss.Failed(false))
        advanceUntilIdle()
        assertNull(model.end)
        assertEquals(listOf(album), model.albums)

        for (leave in listOf<suspend () -> Unit>(
            { model.onSearchQueryChanged("") },
            { model.toggleOfflineOnly().join() },
        )) {
            search(model, "harbor").misses(FfiCatalogMiss.TimedOut(false))
            advanceUntilIdle()
            model.askCatalogAgain()
            advanceUntilIdle()
            val late = questions.last()
            leave()
            advanceUntilIdle()
            late.finds(album)
            advanceUntilIdle()
            assertEquals(CatalogSearch(), model.uiState.value.catalog)
            assertEquals(emptyList<Any>(), model.albums)
        }
        assertTrue(model.uiState.value.config.offlineOnly)
        val before = questions.size
        model.submitSearch("harbor")
        advanceUntilIdle()
        assertEquals("Offline Only asks nobody", before, questions.size)
        model.toggleOfflineOnly().join()
        advanceUntilIdle()
        assertEquals("harbor", questions.drop(before).single().query)
    }

    @Test
    fun anAnswerAfterSigningOutChangesNothing() = test { model ->
        search(model, "harbor").misses(FfiCatalogMiss.TimedOut(false))
        advanceUntilIdle()
        model.openDirectSearch()
        advanceUntilIdle()
        assertTrue(model.direct.ui.value.isOpen)
        model.askCatalogAgain()
        advanceUntilIdle()

        model.disconnectSession()
        questions.last().finds(album)
        model.disconnectSessionJob?.join()
        advanceUntilIdle()
        assertEquals(CatalogSearch(), model.uiState.value.catalog)
        assertEquals(emptyList<Any>(), model.albums)
        assertFalse(model.direct.ui.value.isOpen)
    }

    @Test
    fun anAlbumThatDidNotOpenIsAskedForAgain() = test { model ->
        model.openRemoteAlbum(album)
        advanceUntilIdle()
        albumAnswers.last().completeExceptionally(FfiCatalogMiss.Failed(false))
        advanceUntilIdle()
        assertEquals(CatalogTrouble.FAILED, model.uiState.value.remoteAlbumDetail?.miss)

        repeat(2) { model.retryRemoteAlbum() }
        advanceUntilIdle()
        assertEquals(2, albumAnswers.size)
        assertEquals("the card stays meanwhile", CatalogTrouble.FAILED, model.uiState.value.remoteAlbumDetail?.miss)
        model.closeRemoteAlbum()
        albumAnswers.last().completeExceptionally(FfiCatalogMiss.NotThere())
        advanceUntilIdle()
        assertNull(model.uiState.value.remoteAlbumDetail)
    }

    @Test
    fun directSearchOpensWithTheWordsAndSearchesOnlyWhenAsked() = test { model ->
        search(model, "driftwood").misses(FfiCatalogMiss.TimedOut(false))
        advanceUntilIdle()
        model.openDirectSearch()
        advanceUntilIdle()
        assertTrue(model.direct.ui.value.isOpen)
        assertEquals(services, model.direct.ui.value.services)
        assertEquals("driftwood", model.uiState.value.searchQuery)
        assertEquals(emptyList<Any>(), stub.picks.opened)

        model.setDirectSearchWords("driftwood codes ")
        model.direct.setScope(FfiDirectScope.FILES)
        model.direct.toggle("airdcpp")
        model.searchDirect()
        advanceUntilIdle()
        val words = FfiPickTarget.Words("driftwood codes", FfiDirectScope.FILES, listOf("slskd"))
        assertEquals(listOf(words), stub.picks.opened.map { it.target })
        assertEquals("the catalog is not asked for them", 1, questions.size)

        model.direct.toggle("slskd")
        model.searchDirect()
        assertTrue(model.direct.ui.value.hasNoneTicked)
        assertEquals("nobody is asked", 1, stub.picks.opened.size)
        assertEquals(words, model.direct.picks.shown.value?.of?.target)

        // With the same words Search is as it was left.
        model.setDirectSearchWords("driftwood")
        model.leaveDirectSearch()
        advanceUntilIdle()
        assertEquals(CatalogWhy.Missed(CatalogTrouble.TIMED_OUT), model.end?.why)
        assertEquals(1, questions.size)
        model.openDirectSearch()
        assertNull("what was found for other words is gone", model.direct.picks.shown.value)
        model.setDirectSearchWords("codes")
        model.leaveDirectSearch()
        advanceUntilIdle()
        assertEquals("codes", questions.last().query)
    }

    @Test
    fun directSearchIsClosedByOfflineOnly() = test { model ->
        model.openDirectSearch()
        model.setDirectSearchWords("driftwood")
        model.searchDirect()
        advanceUntilIdle()
        model.toggleOfflineOnly().join()
        advanceUntilIdle()
        assertFalse(model.direct.ui.value.isOpen)
        assertNull(model.direct.picks.shown.value)
        model.openDirectSearch()
        assertFalse(model.direct.ui.value.isOpen)
        model.toggleOfflineOnly().join()
        advanceUntilIdle()
    }

    @Test
    fun aDirectDownloadLeavesItsPageOpenAndGivesOneMessage() = test { model ->
        model.selectTab(AppTab.SEARCH)
        model.openDirectSearch()
        model.setDirectSearchWords("driftwood")
        model.searchDirect()
        advanceUntilIdle()
        stub.picks.opened.single().answers(oneNotShared, allQueued)
        advanceUntilIdle()
        assertEquals(oneNotShared, model.direct.picks.shown.value?.view)
        assertEquals("one place has the messages of all pages", PickNotice.Queued(allQueued), model.sourcePicks.notice.value)
        model.sourcePicks.dismissNotice()

        // Out of sight it says that a song is missing, on the page the page does.
        for ((leave, says) in listOf<Pair<() -> Unit, Boolean>>({} to false, { model.leaveDirectSearch() } to true)) {
            leave()
            stub.picks.opened.single().answers(oneNotShared)
            advanceUntilIdle()
            assertEquals(says, model.sourcePicks.notice.value is PickNotice.Missing)
        }
        // Clear takes the results away, and not the words of Search with them.
        model.openDirectSearch()
        model.searchDirect()
        model.clearDirectSearch()
        assertNull(model.direct.picks.shown.value)
        assertEquals("", model.uiState.value.searchQuery)
    }
}
