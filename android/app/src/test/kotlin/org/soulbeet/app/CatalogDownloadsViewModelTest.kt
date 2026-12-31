package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiAcquireAndPlayEvent
import org.soulbeet.core.FfiAcquireAndPlayStage
import org.soulbeet.core.FfiAcquireChoiceCandidate
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDownloadRefusal
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPickFound
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en")
class CatalogDownloadsViewModelTest {
    private val main = StandardTestDispatcher()
    private val asked = ConcurrentLinkedQueue<String>()
    private val requests = ConcurrentLinkedQueue<JSONObject>()
    private val answers = ConcurrentHashMap(mapOf(ACQUIRE to STARTED))
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = mapOf("s-1" to owned("s-1"), "s-2" to owned("s-2")))
    private val song = catalogSong("Tidal Memory")
    private val album = catalogAlbum("Driftwood Codes")

    @get:Rule
    val models = MainViewModelRule(main)

    private suspend fun viewModel(): MainViewModel {
        val answered = SoulbeetApiClient(OkHttpClient.Builder().addInterceptor(::answer).build())
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext<Application>(), answered))
        models.started(vm)
        vm.coreClientProvider = { core }
        vm.ioDispatcher = main
        models.signIn(
            vm,
            PersistedAppConfig(
                serverUrl = "https://music.example.com", authKind = StoredAuthKind.BEARER, authToken = "token",
            ),
        )
        return vm
    }

    private fun answer(chain: Interceptor.Chain): Response {
        val path = chain.request().url.encodedPath
        asked += path
        if (path == ACQUIRE) {
            val sent = Buffer().also { chain.request().body!!.writeTo(it) }.readUtf8()
            requests += JSONObject(sent).getJSONObject("req")
        }
        val answer = answers[path]
        return Response.Builder()
            .request(chain.request()).protocol(Protocol.HTTP_1_1).code(if (answer == null) 500 else 200).message("-")
            .body((answer ?: "{}").toResponseBody("application/json".toMediaType()))
            .build()
    }

    private fun TestScope.waitFor(what: String, done: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!done() && System.nanoTime() < end) {
            // Until idle would wait out the time after which a row is given up.
            testScheduler.advanceTimeBy(250)
            testScheduler.runCurrent()
            Thread.sleep(5)
        }
        assertTrue(what, done())
    }

    /** No time passes: another device plays on, and one that stays away is given up after a while. */
    private fun TestScope.atOnce(what: String, done: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!done() && System.nanoTime() < end) {
            testScheduler.runCurrent()
            Thread.sleep(5)
        }
        testScheduler.runCurrent()
        assertTrue(what, done())
    }

    private fun downloads() = asked.count { it == ACQUIRE }

    private fun MainViewModel.slot() = uiState.value.trackAcquireStates[acquireTrackKey(song)]

    private fun TestScope.accepted(vm: MainViewModel) = waitFor("the answer") {
        (vm.slot() as? TrackAcquireState.InFlight)?.requestId == "req-1"
    }

    private fun says(stage: FfiAcquireAndPlayStage) = FfiAcquireAndPlayEvent(
        requestId = "req-1", artist = song.artist, title = song.title, recordingMbid = null, stage = stage,
    )

    private fun arrives(songId: String) = says(
        FfiAcquireAndPlayStage.Ready(
            navidromeSongId = songId, codec = "FLAC", isLossy = false, alreadyOwned = false, backendId = "slskd",
        ),
    )

    private val lost = FfiAcquireAndPlayStage.Failed(
        code = "transfer_timed_out", message = "raw words", missesInLibrary = false,
        problem = FfiTransferProblem.TOOK_TOO_LONG,
    )

    private fun MainViewModel.albumSlot() = uiState.value.catalogStates.of(album)

    /** What the server says of its files comes with every list. */
    private fun MainViewModel.lists(list: FfiTransferSnapshot) {
        updateUiStateForTest { it.copy(transferSnapshot = list) }
        reconcileAcquisitionsFromTransferSnapshot(list)
    }

    @Test
    fun lookingAtTheCatalogDownloadsNothing() = runTest(main) {
        val vm = viewModel()
        vm.openRemoteTrack(song)
        assertEquals("its album", album.id, (vm.uiState.value.catalogPages.last() as RemoteAlbumDetailUi).album.id)
        vm.openRemoteTrack(song.copy(albumId = null))
        assertTrue("a song without an album has a page of its own", vm.uiState.value.catalogPages.last() is RemoteSongDetailUi)
        vm.openRemoteArtistNamed("artist", song.artist, song.provider)
        vm.openRemoteAlbum(album)
        vm.openDownloadOptions(song)
        vm.openDownloadOptions(album)
        testScheduler.advanceUntilIdle()
        assertEquals(0, downloads())
        assertEquals(emptyList<String>(), core.askedAlbums)
    }

    @Test
    fun aSongIsAskedForOnceFromWhereverItIsPressed() = runTest(main) {
        val vm = viewModel()
        // The cloud twice, then both entries of a menu.
        vm.pressRemoteTrack(song)
        vm.pressRemoteTrack(song)
        vm.getRemoteTrack(song, play = true)
        vm.getRemoteTrack(song, play = false)
        accepted(vm)
        vm.pressRemoteTrack(song)
        testScheduler.advanceUntilIdle()
        assertEquals(1, downloads())

        vm.pressRemoteAlbum(album)
        vm.pressRemoteAlbum(album)
        vm.downloadRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        assertEquals(listOf(album.id), core.askedAlbums)
    }

    private val sharedLink = "https://deezer.example/track/7"
    private val sharedKey = acquireTrackKey(mbid = "rec-7", artist = song.artist, title = song.title)

    /** The sheet for a song that was shared from another app. */
    private suspend fun TestScope.shares(vm: MainViewModel, ownedAs: String? = null): ResolvedShareUrlUi.Track {
        val owned = ownedAs?.let { ""","already_owned_song_id": "$it"""" }.orEmpty()
        answers["/api/share/resolve"] =
            """{"kind": "track", "platform": "deezer", "source_url": "$sharedLink", "artist": "${song.artist}", "title": "${song.title}", "recording_mbid": "rec-7"$owned}"""
        vm.handleIncomingRoute(IncomingRoute.SharedText(sharedLink))
        waitFor("the shared song") { vm.shareCaptureState.value.resolved != null }
        return vm.shareCaptureState.value.resolved as ResolvedShareUrlUi.Track
    }

    private fun MainViewModel.sharePresses() = listOf(::playSharedTrackNow, ::addSharedTrackToLibrary)

    @Test
    fun aSharedSongThatIsNotAskedForKeepsItsSheetWhichSaysWhy() = runTest(main) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val onItsWay = object : CoreClient by core {
            override suspend fun listedSongs(songs: List<FfiOnlineTrackMatch>) = songs.map { FfiTransferState.DOWNLOADING }
        }
        val asking = TrackAcquireState.InFlight(artist = song.artist, title = song.title, plays = null)
        val reasons = listOf<Triple<String, Int, (MainViewModel) -> Unit>>(
            Triple("Offline only", R.string.modal_offline_refused) { vm ->
                vm.updateUiStateForTest { it.copy(config = it.config.copy(offlineOnly = true)) }
            },
            Triple("an old list", R.string.search_held_no_connection) { vm ->
                val old = transferList().copy(freshness = FfiFreshness.STALE, holdsRequests = true)
                vm.updateUiStateForTest { it.copy(transferSnapshot = old) }
            },
            Triple("a download of the household", R.string.search_state_already_downloading) { vm -> vm.coreClientProvider = { onItsWay } },
            Triple("a request of its own", R.string.search_state_already_downloading) { vm ->
                vm.updateUiStateForTest { it.copy(trackAcquireStates = mapOf(sharedKey to asking)) }
            },
        )
        for ((what, why, arrange) in reasons) {
            for (press in 0..1) {
                val vm = viewModel()
                val shared = shares(vm)
                arrange(vm)
                vm.sharePresses()[press](shared)
                testScheduler.advanceUntilIdle()
                val sheet = vm.shareCaptureState.value
                assertTrue("$what, press $press", sheet.isOpen)
                assertEquals("$what, press $press", app.getString(why), sheet.errorMessage)
                assertNull("$what, press $press", vm.uiState.value.notice)
                assertEquals("$what, press $press", 0, downloads())
            }
        }
    }

    @Test
    fun aSharedSongOfTheLibraryPlaysAndIsNeverAddedAgain() = runTest(main) {
        val vm = viewModel()
        val before = vm.musicChoice()
        vm.addSharedTrackToLibrary(shares(vm, ownedAs = "s-1"))
        testScheduler.advanceUntilIdle()
        assertTrue(vm.shareCaptureState.value.isOpen)
        assertEquals("${song.title} is already in your library", vm.shareCaptureState.value.errorMessage)
        assertEquals(before, vm.musicChoice())

        vm.playSharedTrackNow(shares(vm, ownedAs = "s-1"))
        waitFor("it never played") { vm.musicChoice() != before }
        assertFalse(vm.shareCaptureState.value.isOpen)
        assertEquals(0, downloads())
    }

    @Test
    fun aSharedSongIsAskedForLikeOneOfSearchAndLeadsToItsSources() = runTest(main) {
        for (press in 0..1) {
            val vm = viewModel()
            requests.clear()
            vm.sharePresses()[press](shares(vm))
            waitFor("the answer") { (vm.uiState.value.trackAcquireStates[sharedKey] as? TrackAcquireState.InFlight)?.requestId == "req-1" }
            assertFalse(vm.shareCaptureState.value.isOpen)
            assertEquals(listOf(press == 0), requests.map { it.opt("play_now") })
            assertNotNull("the listener hears of it", vm.uiState.value.notice)

            val sources = TrackAcquireState.NeedsManualChoice(
                "search-1", emptyList(), bestScore = 0.4, threshold = 0.8,
                request = TrackAcquireState.InFlight(artist = song.artist, title = song.title, plays = null),
            )
            val shared = shares(vm)
            vm.updateUiStateForTest { it.copy(trackAcquireStates = mapOf(sharedKey to sources), notice = null) }
            vm.sharePresses()[press](shared)
            testScheduler.advanceUntilIdle()
            assertFalse(vm.shareCaptureState.value.isOpen)
            assertNotNull("its sources open", vm.sourcePicks.shown.value)
            assertNull(vm.uiState.value.notice)
            assertEquals(1, requests.size)
        }
    }

    @Test
    fun aSongKeepsItsPlaceInTheCatalogWhileItWaits() = runTest(main) {
        val vm = viewModel()
        val wanted = FfiPickTarget.Song(song.title, song.artist, song.album, null, 214u, "mb:track:r:t", 2u, 7u)
        vm.lists(waits(waitingGroup("job-1", wanted)))
        vm.askAgain(vm.uiState.value.transferSnapshot.waiting.single())
        waitFor("it was never asked") { requests.isNotEmpty() }
        val sent = requests.single()
        assertEquals(listOf("mb:track:r:t", 2, 7), listOf("key", "disc", "position").map { sent.opt(it) })

        vm.openDownloadOptions(catalogSong("Salt Lines").copy(key = "mb:track:r:u", disc = 1u, position = 3u))
        testScheduler.advanceUntilIdle()
        val looked = core.picks.opened.single().target as FfiPickTarget.Song
        assertEquals(Triple("mb:track:r:u", 1u, 3u), Triple(looked.key, looked.disc, looked.position))
    }

    @Test
    fun aSongThatWasAskedForWithPlayPlaysOnceItIsThere() = runTest(main) {
        val vm = viewModel()
        val before = vm.musicChoice()
        vm.pressRemoteTrack(song)
        accepted(vm)
        assertEquals("somebody waits to hear it", listOf(true), requests.map { it.opt("play_now") })
        assertEquals("nothing plays before it is there", before, vm.musicChoice())
        vm.onAcquireAndPlayEvent(arrives("s-1"))
        waitFor("it never played") { vm.musicChoice() != before }
        assertEquals(TrackAcquireState.InLibrary("s-1"), vm.slot())
    }

    @Test
    fun downloadOnlyNeverStartsMusicNorDoesItsRetry() = runTest(main) {
        val vm = viewModel()
        val before = vm.musicChoice()
        answers.remove(ACQUIRE)
        vm.getRemoteTrack(song, play = false)
        waitFor("the failure") { vm.slot() is TrackAcquireState.Failed }
        answers[ACQUIRE] = STARTED
        vm.pressRemoteTrack(song)
        accepted(vm)
        assertEquals(2, downloads())
        assertEquals("nobody waits to hear it", listOf(false, false), requests.map { it.opt("play_now") })
        vm.onAcquireAndPlayEvent(arrives("s-1"))
        waitFor("it never came") { vm.slot() is TrackAcquireState.InLibrary }
        testScheduler.advanceUntilIdle()
        assertEquals(before, vm.musicChoice())
        // Its triangle plays it from the library, without another download.
        vm.pressRemoteTrack(song)
        waitFor("the triangle did nothing") { vm.musicChoice() != before }
        assertEquals(2, downloads())
    }

    /** Its file was lost, the server went on, and a second press asked for the same song. */
    private suspend fun TestScope.stillPlaysAfterItWasLost(song: FfiOnlineTrackMatch) {
        val vm = viewModel()
        fun MainViewModel.slot() = uiState.value.trackAcquireStates[acquireTrackKey(song)]
        fun accepted(request: String) = waitFor("the answer") { (vm.slot() as? TrackAcquireState.InFlight)?.requestId == request }
        fun FfiAcquireAndPlayEvent.known() = copy(recordingMbid = song.mbid.ifBlank { null })
        val before = vm.musicChoice()
        vm.pressRemoteTrack(song)
        accepted("req-1")
        vm.lists(transferList(requests = mapOf("j-1" to FfiStanding.Failed(FfiTransferProblem.SOURCE_OFFLINE))))
        assertEquals("The source went offline", (vm.slot() as TrackAcquireState.Failed).message)
        vm.onAcquireAndPlayEvent(says(lost).known())
        assertEquals("The source took too long", (vm.slot() as TrackAcquireState.Failed).message)
        answers[ACQUIRE] = STARTED.replace("req-1", "req-2").replace("j-1", "j-2")
        vm.pressRemoteTrack(song)
        waitFor("the second request") { downloads() == 2 }
        accepted("req-2")
        assertEquals(listOf(true, true), requests.map { it.opt("play_now") })
        vm.onAcquireAndPlayEvent(arrives("s-1").known().copy(requestId = "req-2"))
        waitFor("it never played") { vm.musicChoice() != before }
    }

    @Test
    fun aSongThatWasAskedForWithPlayStillPlaysAfterItWasLost() = runTest(main) { stillPlaysAfterItWasLost(song) }

    /** MusicBrainz names the recording, and so do the messages about it. */
    @Test
    fun aRecordingThatWasAskedForWithPlayStillPlaysAfterItWasLost() = runTest(main) {
        stillPlaysAfterItWasLost(song.copy(mbid = "recording-1"))
    }

    @Test
    fun theServerMayFindItAfterAFileWasLost() = runTest(main) {
        val vm = viewModel()
        val before = vm.musicChoice()
        vm.pressRemoteTrack(song)
        accepted(vm)
        vm.lists(transferList(requests = mapOf("j-1" to FfiStanding.Failed(FfiTransferProblem.SOURCE_OFFLINE))))
        vm.onAcquireAndPlayEvent(arrives("s-1"))
        waitFor("it never played") { vm.musicChoice() != before }
        assertEquals(TrackAcquireState.InLibrary("s-1"), vm.slot())
    }

    @Test
    fun aSongThatWasThereAlreadyPlaysOrIsNamed() = runTest(main) {
        val vm = viewModel()
        answers[ACQUIRE] = """{"request_id": "", "status": {"kind": "already_owned", "navidrome_song_id": "s-1"}}"""
        val before = vm.musicChoice()
        vm.getRemoteTrack(song, play = false)
        assertEquals("Tidal Memory is already in your library", vm.uiState.first { it.notice != null }.notice?.message)
        testScheduler.advanceUntilIdle()
        assertEquals(before, vm.musicChoice())
        vm.updateUiStateForTest { it.copy(trackAcquireStates = emptyMap(), ownedRemoteTrackIds = emptyMap(), notice = null) }
        vm.getRemoteTrack(song, play = true)
        waitFor("it never played") { vm.musicChoice() != before }
    }

    @Test
    fun aRefusalIsToldInWordsForTheListener() = runTest(main) {
        val vm = viewModel()
        answers.remove(ACQUIRE)
        core.songRefusal = FfiDownloadRefusal("search_no_results", FfiTransferProblem.NOT_FOUND)
        vm.pressRemoteTrack(song)
        waitFor("the failure") { vm.slot() is TrackAcquireState.Failed }
        core.albumRefusal = FfiException.DownloadRefused("search_no_results", FfiTransferProblem.NOT_FOUND)
        vm.pressRemoteAlbum(album)
        waitFor("the failure") { vm.albumSlot() is CatalogSlot.Failed }
        assertEquals(CatalogSlot.Failed("No source has this song"), vm.uiState.value.catalogStates.of(song))
        assertEquals(CatalogSlot.Failed("No matching files were found."), vm.albumSlot())
    }

    @Test
    fun anAlbumWhoseLastMessageWasLostIsFreeAfterTheNextList() = runTest(main) {
        val vm = viewModel()
        vm.lists(transferList(lists = 1u))
        vm.pressRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        vm.lists(transferList(lists = 1u))
        assertEquals("the server still looks for it", CatalogSlot.Getting(), vm.albumSlot())
        vm.pressRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        assertEquals(1, core.askedAlbums.size)
        // The connection was gone, and a new one began with a new list.
        vm.lists(transferList(lists = 2u))
        assertEquals(CatalogSlot.Get, vm.albumSlot())
        vm.pressRemoteAlbum(album)
        vm.pressRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        assertEquals("a press asks once more", 2, core.askedAlbums.size)
    }

    @Test
    fun afterANewListItsFilesSayWhatBecameOfAnAlbum() = runTest(main) {
        val vm = viewModel()
        vm.pressRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        val batch = "batch-${album.id}"
        fun files(lists: UInt, standing: FfiStanding) = vm.lists(transferList(lists, requests = mapOf(batch to standing)))
        files(2u, FfiStanding.Getting(40u))
        assertEquals(CatalogSlot.Getting(40), vm.albumSlot())
        files(2u, FfiStanding.Ready)
        assertEquals("what has come can play", CatalogSlot.Ready, vm.albumSlot())
        vm.updateUiStateForTest { it.copy(albumDownloadStates = emptyMap(), transferSnapshot = null) }
        vm.pressRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        files(3u, FfiStanding.Failed(FfiTransferProblem.SOURCE_OFFLINE))
        assertEquals(CatalogSlot.Failed("The source went offline"), vm.albumSlot())
    }

    @Test
    fun whatWasAskedForElsewhereIsNotAskedForAgain() = runTest(main) {
        val vm = viewModel()
        val getting = FfiStanding.Getting(12u)
        vm.lists(transferList(songs = mapOf(song.nameKey!! to getting), albums = mapOf(album.nameKey!! to getting)))
        vm.pressRemoteTrack(song)
        vm.pressRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        assertEquals(0, downloads())
        assertEquals(emptyList<String>(), core.askedAlbums)
        assertEquals(CatalogSlot.Getting(12), vm.albumSlot())
    }

    private val songWanted = FfiPickTarget.Song(song.title, song.artist, song.album, null, 214u, null, null, null)
    private val albumWanted = FfiPickTarget.Album(album.id, album.title, album.artist)
    private val source = FfiAcquireChoiceCandidate(
        source = "peer", groupId = "g1", title = song.title, artist = song.artist, backend = "slskd",
        itemCount = 1u, expectedCount = 1u, totalSize = 30_000_000uL, quality = "FLAC", score = 0.8,
        rawItemsJson = listOf("""{"id":"tidal.flac"}"""),
    )

    private fun waits(vararg groups: FfiTransferGroup) = transferList().copy(groups = groups.toList())

    /** An app that has just started, so only the server knows what waits. */
    private suspend fun afterARestart(): MainViewModel = viewModel().also {
        core.waitingFound["job-1"] = FfiPickFound("search-1", listOf(source))
        core.waitingFound["job-2"] = FfiPickFound("search-2", listOf(source))
        it.lists(waits(waitingGroup("job-1", songWanted), waitingGroup("job-2", albumWanted)))
    }

    @Test
    fun whatWaitsForASourceOpensWithTheOnesThatWereFound() = runTest(main) {
        val vm = afterARestart()
        vm.setShowTransfersSheet(true)
        val waiting = vm.uiState.value.transferSnapshot.waiting
        repeat(2) { vm.pickSource(waiting[0]) }
        testScheduler.advanceUntilIdle()
        assertEquals("two presses ask once", listOf("sources job-1"), core.askedOfWaiting)
        val opened = core.picks.opened.single()
        assertEquals(songWanted, opened.target)
        assertEquals(core.waitingFound["job-1"], opened.found)
        assertFalse("the page is in front", vm.uiState.value.showTransfersSheet)

        vm.sourcePicks.hide()
        vm.pickSource(waiting[1])
        testScheduler.advanceUntilIdle()
        assertEquals(albumWanted, core.picks.opened.last().target)
        assertEquals("looking downloads nothing", 0, downloads() + core.askedAlbums.size)
    }

    @Test
    fun searchOffersTheSameChoiceAndNoSecondDownload() = runTest(main) {
        val vm = afterARestart()
        assertEquals(CatalogSlot.Choose, vm.uiState.value.catalogStates.of(song))
        assertEquals(CatalogSlot.Choose, vm.albumSlot())
        vm.getRemoteTrack(song, play = true)
        testScheduler.advanceUntilIdle()
        vm.sourcePicks.hide()
        vm.downloadRemoteAlbum(album)
        testScheduler.advanceUntilIdle()
        assertEquals(listOf(songWanted, albumWanted), core.picks.opened.map { it.target })
        assertEquals(0, downloads() + core.askedAlbums.size)
    }

    @Test
    fun aChoiceMadeElsewhereIsNotOfferedAgain() = runTest(main) {
        val vm = afterARestart()
        val waiting = vm.uiState.value.transferSnapshot.waiting[0]
        core.waitingFound.clear()
        vm.pickSource(waiting)
        testScheduler.runCurrent()
        assertEquals(emptyList<Any>(), core.picks.opened)
        assertEquals(
            "Tidal Memory may be on its way. Check Transfers before you send it again.", vm.uiState.value.notice?.message,
        )
        vm.lists(transferList(lists = 2u))
        assertEquals(CatalogSlot.Get, vm.uiState.value.catalogStates.of(song))
    }

    @Test
    fun anOldListAndOfflineOnlyOfferNoChoice() = runTest(main) {
        val vm = afterARestart()
        val list = checkNotNull(vm.uiState.value.transferSnapshot)
        val waiting = list.waiting[0]
        vm.updateUiStateForTest { it.copy(transferSnapshot = list.copy(holdsRequests = true)) }
        vm.pickSource(waiting)
        vm.askAgain(waiting)
        vm.updateUiStateForTest { it.copy(transferSnapshot = list, config = it.config.copy(offlineOnly = true)) }
        vm.pickSource(waiting)
        vm.askAgain(waiting)
        testScheduler.advanceUntilIdle()
        assertEquals(emptyList<String>(), core.askedOfWaiting)
        assertEquals(emptyList<Any>(), core.picks.opened)
        assertEquals(0, downloads())
    }

    @Test
    fun tryAgainAsksOnceAndRemoveFromListAsksForNoDownload() = runTest(main) {
        val vm = afterARestart()
        val waiting = vm.uiState.value.transferSnapshot.waiting
        repeat(2) { vm.askAgain(waiting[0]) }
        repeat(2) { vm.askAgain(waiting[1]) }
        waitFor("the answer") { requests.isNotEmpty() }
        testScheduler.advanceUntilIdle()
        assertEquals(1, downloads())
        assertEquals("nothing plays that was only to be downloaded", false, requests.single().opt("play_now"))
        assertEquals(listOf(album.id), core.askedAlbums)

        vm.dismissWaiting(waiting[0])
        testScheduler.advanceUntilIdle()
        assertEquals(listOf("dismiss job-1"), core.askedOfWaiting)
        assertEquals(1, downloads())
    }

    @Test
    fun aChoiceLeavesSearchWithTheListItWasOn() = runTest(main) {
        val vm = viewModel()
        vm.pressRemoteTrack(song)
        accepted(vm)
        vm.onAcquireAndPlayEvent(says(FfiAcquireAndPlayStage.NeedsManualChoice("search-1", listOf(source), 0.8, 0.9)))
        assertTrue(vm.slot() is TrackAcquireState.NeedsManualChoice)
        vm.lists(transferList())
        assertTrue("a list that never had it takes nothing away", vm.slot() is TrackAcquireState.NeedsManualChoice)
        vm.lists(waits(waitingGroup("j-1", songWanted)))
        assertTrue(vm.slot() is TrackAcquireState.NeedsManualChoice)
        vm.lists(transferList(lists = 2u))
        assertNull("another device answered it", vm.slot())
    }

    @Test
    fun aMessageLeadsToTheChoiceWhereItsPageCannotOpenByItself() = runTest(main) {
        val vm = viewModel()
        vm.pressRemoteTrack(song)
        accepted(vm)
        vm.openDownloadOptions(album)
        vm.onAcquireAndPlayEvent(says(FfiAcquireAndPlayStage.NeedsManualChoice("search-1", listOf(source), 0.8, 0.9)))
        testScheduler.advanceTimeBy(1)
        assertEquals("the page in sight stays", albumWanted, vm.sourcePicks.shown.value?.of?.target)
        val notice = checkNotNull(vm.uiState.value.notice)
        assertEquals("No confident match for Tidal Memory.", notice.message)
        assertEquals("Pick source", notice.action?.label)
        notice.action?.run?.invoke()
        assertEquals(FfiPickFound("search-1", listOf(source)), core.picks.opened.last().found)
        assertNull(vm.uiState.value.notice)
    }

    @Test
    fun aSongSentFromAnotherAppSaysThatItNeedsASource() = runTest(main) {
        val vm = viewModel()
        vm.addSharedTrackToLibrary(
            ResolvedShareUrlUi.Track("spotify", "https://open.spotify.com/track/1", song.artist, song.title),
        )
        waitFor("the answer") { downloads() == 1 && vm.uiState.value.notice != null }
        vm.onAcquireAndPlayEvent(says(FfiAcquireAndPlayStage.NeedsManualChoice("search-1", listOf(source), 0.8, 0.9)))
        val notice = checkNotNull(vm.uiState.value.notice)
        assertEquals("No confident match for Tidal Memory.", notice.message)
        assertEquals("nothing opens by itself", emptyList<Any>(), core.picks.opened)
        notice.action?.run?.invoke()
        assertEquals(FfiPickFound("search-1", listOf(source)), core.picks.opened.single().found)
        assertEquals(1, downloads())
    }

    @Test
    fun offlineOnlyLetsGoOfWhatWasAskedFor() = runTest(main) {
        val vm = viewModel()
        vm.pressRemoteTrack(song)
        vm.pressRemoteAlbum(album)
        accepted(vm)
        // Every test reads the same preferences, so offline mode is not saved.
        vm.setOfflineOnlyPrefAction = {}
        vm.setOfflineOnly(true)
        val change = checkNotNull(vm.offlineMode.agree())
        waitFor("Offline Only") { change.isCompleted }
        assertTrue(vm.uiState.value.config.offlineOnly)
        assertEquals(emptyMap<String, Any>(), vm.uiState.value.trackAcquireStates)
        assertEquals(emptyMap<String, Any>(), vm.uiState.value.albumDownloadStates)
        val before = vm.musicChoice()
        vm.onAcquireAndPlayEvent(arrives("s-1"))
        testScheduler.advanceUntilIdle()
        assertEquals("nothing starts to play by itself", before, vm.musicChoice())
        vm.pressRemoteAlbum(album)
        assertEquals("No download starts", 1, core.askedAlbums.size)
    }

    @Test
    fun theFolderIsAskedForWhereverAPageOfTheCatalogOpens() = runTest(main) {
        val vm = viewModel()
        answers[FOLDER] = "null"
        vm.selectTab(AppTab.HOME)
        testScheduler.advanceUntilIdle()
        assertEquals("Home does not need it", 0, asked.count { it == FOLDER })
        vm.openRemoteAlbum(album)
        waitFor("the folder") { vm.uiState.value.folder == FolderCheck.MISSING }
        answers[FOLDER] = """{"id": "f1", "name": "Mine", "path": "/music"}"""
        vm.checkFolder()
        waitFor("Try Again") { vm.uiState.value.folder == FolderCheck.READY }
        assertEquals(AppTab.HOME, vm.uiState.value.selectedTab)
    }

    @Test
    fun everyPageLeadsBackToTheOneItWasOpenedFrom() = runTest(main) {
        val vm = viewModel()
        val names = { vm.uiState.value.catalogPages.map { it.name } }
        val artist = catalogArtist(song.artist)
        vm.openRemoteArtist(artist)
        vm.openRemoteAlbum(album)
        assertEquals(listOf(artist.name, album.title), names())
        // Its artist is the page below.
        vm.openRemoteArtistNamed(artist.id, artist.name, artist.provider)
        assertEquals(listOf(artist.name), names())
        vm.openRemoteAlbum(album)
        vm.openRemoteArtistNamed("another", "Hollow Pines", artist.provider)
        assertEquals(listOf(artist.name, album.title, "Hollow Pines"), names())
        repeat(2) { vm.closeCatalogPage() }
        assertEquals(listOf(artist.name), names())
        vm.closeCatalogPage()
        assertEquals(emptyList<String>(), names())
    }

    @Test
    fun aLateSongNeverReplacesMusicChosenMeanwhile() = runTest(main) {
        val vm = viewModel()
        vm.pressRemoteTrack(song)
        accepted(vm)
        vm.playTrack(owned("s-2"))
        testScheduler.advanceUntilIdle()
        val chosen = vm.musicChoice()
        vm.onAcquireAndPlayEvent(arrives("s-1"))
        waitFor("it never came") { vm.slot() is TrackAcquireState.InLibrary }
        testScheduler.advanceUntilIdle()
        assertEquals(chosen, vm.musicChoice())
    }

    @Test
    fun aLateSongNeverStartsOnADeviceChosenMeanwhile() = runTest(main) {
        val vm = viewModel()
        vm.pressRemoteTrack(song)
        accepted(vm)
        val desk = FfiConnectDevice("desk-1", "Desk", FfiDevicePlatform.DESKTOP, true, 100L, null)
        vm.updateUiStateForTest {
            it.copy(connectState = FfiConnectState(true, listOf(desk), activeDeviceId = null, snapshots = emptyMap()))
        }
        vm.selectRemoteDeviceToControl("desk-1")
        val chosen = vm.musicChoice()
        assertEquals("desk-1", chosen.second)
        vm.onAcquireAndPlayEvent(arrives("s-1"))
        waitFor("it never came") { vm.slot() is TrackAcquireState.InLibrary }
        testScheduler.advanceUntilIdle()
        assertEquals(chosen, vm.musicChoice())
        assertEquals("nothing is sent to it", emptyList<Any>(), core.sentCommands)
    }

    @Test
    fun aSongIsCalledPlayingOnlyWhereItReallyPlays() = runTest(main) {
        val playing = remoteSnapshot(listOf("a"), at = 0, pending = false, playing = true)
        val desk = FfiConnectDevice("desk-1", "Desk", FfiDevicePlatform.DESKTOP, true, 100L, playing)
        val there = FfiConnectState(true, listOf(desk), "desk-1", mapOf("desk-1" to playing))
        for (away in listOf(false, true)) {
            core.live = there
            val vm = viewModel()
            val said = mutableListOf<String>()
            backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) {
                vm.uiState.collect { state -> state.notice?.message?.let { if (said.lastOrNull() != it) said += it } }
            }
            // The clock of a song that plays there never rests, and a failed test would wait for it.
            try {
                vm.onConnectStateUpdated(there)
                vm.selectRemoteDeviceToControl("desk-1")
                vm.pressRemoteTrack(song)
                atOnce("the answer") { (vm.slot() as? TrackAcquireState.InFlight)?.requestId == "req-1" }
                if (away) core.live = FfiConnectState(true, emptyList(), null, emptyMap())
                vm.onConnectStateUpdated(core.live)
                assertEquals(away, vm.uiState.value.awayDevice != null)
                said.clear()
                val sent = core.sentCommands.size
                vm.onAcquireAndPlayEvent(arrives("s-1"))
                atOnce("it never came, away: $away") { vm.slot() is TrackAcquireState.InLibrary }
                val wanted = if (away) listOf("Couldn’t reach Desk. Nothing was changed.") else emptyList()
                assertEquals("away: $away", wanted, said)
                assertEquals("away: $away", away, core.sentCommands.size == sent)
            } finally {
                vm.switchToLocalControl()
            }
        }
    }

    @Test
    fun theFolderIsAskedForAgainAfterSettingsAndAFailureIsNotAMissingFolder() = runTest(main) {
        val vm = viewModel()
        vm.selectTab(AppTab.SEARCH)
        assertEquals(FolderCheck.CHECKING, vm.uiState.value.folder)
        waitFor("the failure") { vm.uiState.value.folder == FolderCheck.UNKNOWN }
        answers[FOLDER] = "null"
        vm.checkFolder()
        waitFor("no folder") { vm.uiState.value.folder == FolderCheck.MISSING }
        answers[FOLDER] = """{"id": "f1", "name": "Mine", "path": "/music"}"""
        vm.setShowSettingsSheet(true)
        vm.setShowSettingsSheet(false)
        waitFor("the folder chosen in Settings") { vm.uiState.value.folder == FolderCheck.READY }
    }

    private companion object {
        const val ACQUIRE = "/api/acquire-and-play"
        const val FOLDER = "/api/folder"
        const val STARTED = """{"request_id": "req-1", "status": {"kind": "started", "batch_id": "b-1", "job_id": "j-1", "backend_ids": ["slskd"]}}"""

        fun owned(id: String) = FfiTrack(
            id = id, title = "Tidal Memory", artistId = "a", artistName = "Static Harbor", albumId = "al",
            albumName = "Driftwood Codes", trackNumber = 1L, discNumber = 1L, durationSecs = 214L, year = 2019L,
            genre = null, bitRate = 1000L, suffix = "flac", contentType = "audio/flac", sizeBytes = 1L, coverArtId = id,
            path = "/music/$id.flac", starred = false, userRating = 0L, playCount = 0L, lastPlayedAt = null,
            musicbrainzId = null, isDiscovery = false, rgTrackGain = null, rgAlbumGain = null, rgTrackPeak = null,
            rgAlbumPeak = null, updatedAt = 0L,
        )
    }
}
