package org.soulbeet.app

import android.app.Application
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.preferencesOf
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.core.CatalogSearchListener
import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogSection
import org.soulbeet.core.FfiCatalogWhy
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.IOException

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class CatalogSearchViewModelTest {
    private class Question(val query: String, val provider: String?, val more: CatalogSearchListener) {
        val answer = CompletableDeferred<FfiRemoteCatalogResults>()

        /** The catalog still looks for [pending]. */
        fun findsFirst(rows: FfiRemoteCatalogResults, vararg pending: FfiCatalogSection) =
            more.onPart(rows.copy(query = query, pending = pending.toList()))

        fun finds(rows: FfiRemoteCatalogResults) = answer.complete(rows.copy(query = query))

        fun misses(why: FfiCatalogMiss) = answer.completeExceptionally(why)

        fun finds(vararg albums: FfiOnlineAlbumMatch) {
            val end = if (albums.isEmpty()) catalogEnd(FfiCatalogWhy.NOTHING) else null
            answer.complete(
                FfiRemoteCatalogResults(
                    query, provider ?: "deezer", false, emptyList(), albums.toList(), emptyList(),
                    catalogTabs(end),
                ),
            )
        }
    }

    private val album = FfiOnlineAlbumMatch(
        "deezer:album:1", "Driftwood Codes", "Static Harbor", null, null, null, null, emptyList(), 3u, "deezer",
    )
    private val questions = mutableListOf<Question>()
    private val albumAnswers = ArrayDeque<CompletableDeferred<FfiRemoteAlbumDetail>>()
    private var lookUps = 0
    private var services: List<FfiDirectService>? = listOf(FfiDirectService("slskd", "Soulseek", false), FfiDirectService("airdcpp", "Direct Connect", true))
    private val stub = ConnectRemoteControlTest.StubCoreClient(emptyMap())
    private val core = object : CoreClient by stub {
        // Answers even when nobody waits for it any more, as the core can.
        override suspend fun searchRemote(query: String, provider: String?, limit: UInt, more: CatalogSearchListener) =
            Question(query, provider, more).also(questions::add).answer.await()

        override suspend fun getRemoteAlbum(albumId: String, title: String) =
            CompletableDeferred<FfiRemoteAlbumDetail>().also(albumAnswers::add).await()

        override suspend fun directSearchServices(): List<FfiDirectService> {
            lookUps += 1
            services?.let { return it }
            throw IllegalStateException("no answer")
        }
    }

    private val main = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(main)

    private fun test(body: suspend TestScope.(MainViewModel) -> Unit) = runTest(main) {
        SoulbeetCoreProvider.clear()
        val app = ApplicationProvider.getApplicationContext<Application>()
        try {
            val model = models.own(MainViewModel(app))
            model.ioDispatcher = main
            model.uiState.first { !it.isBooting }
            model.coreClientProvider = { core }
            body(model)
        } finally {
            // A search is kept among the recent ones, and a write left halfway blocks every test after this one.
            advanceUntilIdle()
            AppPreferencesStore(app).clearRecentSearches()
            SoulbeetCoreProvider.clear()
        }
    }

    private val MainViewModel.card get() = uiState.value.run { catalog.card(searchFilter) }
    private val MainViewModel.albums get() = uiState.value.searchResults?.onlineAlbums.orEmpty()

    private fun TestScope.search(model: MainViewModel, words: String): Question {
        model.submitSearch(words)
        advanceUntilIdle()
        return questions.last()
    }

    @Test
    fun fullStorageDoesNotStopASearchOrRetryTheHistoryWrite() = runTest(main) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        var writes = 0
        val storage = object : DataStore<Preferences> {
            override val data = flowOf(preferencesOf(stringPreferencesKey("device_id") to "phone"))
            override suspend fun updateData(transform: suspend (Preferences) -> Preferences): Preferences {
                writes++
                throw IOException("Storage full")
            }
        }
        val model = models.own(
            MainViewModel(app, preferencesStore = AppPreferencesStore(app, { it }, { it }, storage)),
        )
        model.ioDispatcher = main
        model.uiState.first { !it.isBooting }
        model.coreClientProvider = { core }
        search(model, "driftwood").finds(album)
        advanceUntilIdle()
        assertEquals(listOf(album), model.albums)
        assertEquals(1, questions.size)
        assertEquals(1, writes)
        model.clearRecentSearches()
        advanceUntilIdle()
        assertEquals(2, writes)
    }

    @Test
    fun aCatalogThatDidNotAnswerIsNotCalledEmpty() = test { model ->
        search(model, "driftwood").misses(catalogMissed(FfiCatalogWhy.TIMED_OUT))
        advanceUntilIdle()
        assertEquals(FfiCatalogWhy.TIMED_OUT, model.card?.end?.why)

        search(model, "codes").finds()
        advanceUntilIdle()
        assertEquals(FfiCatalogWhy.NOTHING, model.card?.end?.why)
    }

    @Test
    fun tryAgainAsksTheSameOnceAndDownloadsNothing() = test { model ->
        search(model, "driftwood").misses(catalogMissed(FfiCatalogWhy.FAILED))
        advanceUntilIdle()
        repeat(3) { model.askCatalogAgain() }
        model.askMusicBrainzInstead()
        advanceUntilIdle()
        assertEquals(listOf("driftwood" to null, "driftwood" to null), questions.map { it.query to it.provider })
        assertTrue(model.card!!.asking)

        questions.last().misses(catalogMissed(FfiCatalogWhy.FAILED))
        advanceUntilIdle()
        assertFalse(model.card!!.asking)
        model.askMusicBrainzInstead()
        advanceUntilIdle()
        assertEquals("driftwood" to MUSICBRAINZ, questions.last().run { query to provider })
        questions.last().finds(album)
        advanceUntilIdle()
        assertNull(model.card)
        assertEquals(listOf(album), model.albums)
        assertEquals(emptyList<Any>(), stub.picks.opened)
        assertEquals(emptyMap<String, Any>(), model.uiState.value.albumDownloadStates)
    }

    @Test
    fun anOldAnswerNeverLandsOnWhatCameAfterIt() = test { model ->
        val old = search(model, "driftwood")
        search(model, "codes").finds(album)
        advanceUntilIdle()
        old.misses(catalogMissed(FfiCatalogWhy.FAILED))
        advanceUntilIdle()
        assertNull(model.card)
        assertEquals(listOf(album), model.albums)

        for (leave in listOf<suspend () -> Unit>(
            { model.onSearchQueryChanged("") },
            { model.setOfflineOnly(true).join() },
        )) {
            search(model, "harbor").misses(catalogMissed(FfiCatalogWhy.TIMED_OUT))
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
        model.setOfflineOnly(false).join()
        advanceUntilIdle()
        assertEquals("harbor", questions.drop(before).single().query)
    }

    @Test
    fun eachPartIsShownAndTheNextOneOnlyAddsToIt() = test { model ->
        val question = search(model, "driftwood")
        val songs = listOf(catalogSong("Tidal Memory"))
        question.findsFirst(catalogRows(songs), FfiCatalogSection.ALBUMS, FfiCatalogSection.ARTISTS)
        advanceUntilIdle()
        val first = model.uiState.value
        assertEquals(songs, first.searchResults?.onlineTracks)
        assertTrue("the rest is on its way", first.catalog.isRunning)
        assertEquals(listOf(FfiCatalogSection.ALBUMS, FfiCatalogSection.ARTISTS), first.catalog.pending)

        question.findsFirst(catalogRows(songs, listOf(album)), FfiCatalogSection.ARTISTS)
        advanceUntilIdle()
        question.finds(catalogRows(songs, listOf(album), listOf(catalogArtist("Static Harbor"))))
        advanceUntilIdle()
        val whole = model.uiState.value.catalog
        assertFalse(whole.isRunning)
        assertEquals(first.catalog.blocks, whole.blocks.take(1))
        assertEquals(
            listOf(FfiCatalogSection.TRACKS, FfiCatalogSection.ALBUMS, FfiCatalogSection.ARTISTS),
            whole.blocks.map { it.kind },
        )
        assertEquals("one question", 1, questions.size)
    }

    @Test
    fun aPartOfASearchThatWasReplacedNeverLands() = test { model ->
        val old = search(model, "driftwood")
        val next = search(model, "codes")
        old.findsFirst(catalogRows(listOf(catalogSong("Tidal Memory"))), FfiCatalogSection.ALBUMS)
        advanceUntilIdle()
        assertNull(model.uiState.value.searchResults?.onlineTracks?.firstOrNull())
        next.finds(album)
        advanceUntilIdle()
        old.findsFirst(catalogRows(listOf(catalogSong("Tidal Memory"))), FfiCatalogSection.ALBUMS)
        advanceUntilIdle()
        assertEquals(listOf(album), model.albums)
        assertFalse(model.uiState.value.catalog.isRunning)

        val same = search(model, "codes")
        same.findsFirst(catalogRows(albums = listOf(album)), FfiCatalogSection.TRACKS)
        model.setOfflineOnly(true).join()
        advanceUntilIdle()
        assertEquals("Offline Only lets go of it", CatalogSearch(), model.uiState.value.catalog)
        model.setOfflineOnly(false).join()
        advanceUntilIdle()
    }

    @Test
    fun anAnswerAfterSigningOutChangesNothing() = test { model ->
        search(model, "harbor").misses(catalogMissed(FfiCatalogWhy.TIMED_OUT))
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

    private fun missedPage(model: MainViewModel) = (model.uiState.value.catalogPages.last() as RemoteAlbumDetailUi).miss?.why

    @Test
    fun anAlbumThatDidNotOpenIsAskedForAgain() = test { model ->
        model.openRemoteAlbum(album)
        advanceUntilIdle()
        albumAnswers.last().completeExceptionally(catalogMissed(FfiCatalogWhy.FAILED))
        advanceUntilIdle()
        assertEquals(FfiCatalogWhy.FAILED, missedPage(model))

        repeat(2) { model.retryCatalogPage() }
        advanceUntilIdle()
        assertEquals(2, albumAnswers.size)
        assertEquals("the card stays meanwhile", FfiCatalogWhy.FAILED, missedPage(model))
        model.closeCatalogPage()
        albumAnswers.last().completeExceptionally(catalogMissed(FfiCatalogWhy.NOT_THERE))
        advanceUntilIdle()
        assertEquals(emptyList<CatalogPage>(), model.uiState.value.catalogPages)
    }

    @Test
    fun directSearchOpensWithTheWordsAndSearchesOnlyWhenAsked() = test { model ->
        search(model, "driftwood").misses(catalogMissed(FfiCatalogWhy.TIMED_OUT))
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

        stub.picks.opened.single().shows(pickView(searching = true))
        advanceUntilIdle()
        model.searchDirect()
        assertEquals("the same is asked once while it runs", 1, stub.picks.opened.size)
        model.direct.toggle("slskd")
        model.searchDirect()
        assertTrue(model.direct.ui.value.hasNoneTicked)
        assertEquals("nobody is asked", 1, stub.picks.opened.size)
        assertEquals(words, model.direct.picks.shown.value?.of?.target)

        // With the same words Search is as it was left.
        model.setDirectSearchWords("driftwood")
        model.leaveDirectSearch()
        advanceUntilIdle()
        assertEquals(FfiCatalogWhy.TIMED_OUT, model.card?.end?.why)
        assertEquals(1, questions.size)
        model.openDirectSearch()
        assertNull("what was found for other words is gone", model.direct.picks.shown.value)
        model.setDirectSearchWords("codes")
        model.leaveDirectSearch()
        advanceUntilIdle()
        assertEquals("codes", questions.last().query)
    }

    @Test
    fun somethingElseMayBeSearchedForAtOnce() = test { model ->
        model.openDirectSearch()
        model.setDirectSearchWords("driftwood")
        advanceUntilIdle()
        val search = {
            model.searchDirect()
            stub.picks.opened.last().shows(pickView(searching = true))
            advanceUntilIdle()
        }
        search()
        for (change in listOf<() -> Unit>(
            { model.setDirectSearchWords("codes") },
            { model.direct.setScope(FfiDirectScope.FILES) },
            { model.direct.toggle("airdcpp") },
        )) {
            change()
            repeat(2) { search() }
        }
        assertEquals(4, stub.picks.opened.size)
        stub.picks.opened.last().answers(oneNotShared)
        advanceUntilIdle()
        model.searchDirect()
        assertEquals("once it ended it can be asked again", 5, stub.picks.opened.size)
    }

    @Test
    fun clearIsNoSearchWithoutASource() = test { model ->
        model.openDirectSearch()
        model.setDirectSearchWords("driftwood")
        advanceUntilIdle()
        services!!.forEach { model.direct.toggle(it.id) }
        model.clearDirectSearch()
        assertFalse(model.direct.ui.value.hasNoneTicked)
        model.searchDirect()
        assertFalse("an empty field is no search", model.direct.ui.value.hasNoneTicked)
    }

    @Test
    fun theServicesAreAskedForWhenThePageComesIntoSightAndWhenTheyAreMissing() = test { model ->
        val known = services!!
        services = null
        model.openDirectSearch()
        assertFalse("nothing may stand below them yet", model.direct.ui.value.isSettled)
        advanceUntilIdle()
        assertTrue("nobody could say", model.direct.ui.value.isSettled)
        assertNull(model.direct.ui.value.services)

        services = known
        model.setDirectSearchWords("driftwood")
        model.searchDirect()
        advanceUntilIdle()
        assertEquals(known, model.direct.ui.value.services)
        assertEquals(2, lookUps)

        services = known.take(1)
        model.direct.cameIntoSight()
        assertTrue("the old ones stay until then", model.direct.ui.value.isSettled)
        assertEquals(known, model.direct.ui.value.services)
        advanceUntilIdle()
        assertEquals(known.take(1), model.direct.ui.value.services)
    }

    @Test
    fun directSearchIsClosedByOfflineOnly() = test { model ->
        model.openDirectSearch()
        model.setDirectSearchWords("driftwood")
        model.searchDirect()
        advanceUntilIdle()
        model.setOfflineOnly(true).join()
        advanceUntilIdle()
        assertFalse(model.direct.ui.value.isOpen)
        assertNull(model.direct.picks.shown.value)
        model.openDirectSearch()
        assertFalse(model.direct.ui.value.isOpen)
        model.setOfflineOnly(false).join()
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
