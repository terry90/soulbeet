package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiAcquireAndPlayEvent
import org.soulbeet.core.FfiAcquireAndPlayStage
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiTrack
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.TimeUnit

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

    @Before
    fun setUp() = Dispatchers.setMain(main)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private suspend fun viewModel(): MainViewModel {
        val vm = MainViewModel(ApplicationProvider.getApplicationContext<Application>())
        vm.uiState.first { !it.isBooting }
        // The saved settings arrive on their own and would sign the test out again.
        ApplicationProvider.getApplicationContext<SoulbeetApplication>().preferencesStore.setOledMode(true)
        vm.uiState.first { it.config.oledMode }
        vm.coreClientProvider = { core }
        vm.ioDispatcher = main
        vm.apiClient = SoulbeetApiClient(
            OkHttpClient.Builder().addInterceptor { chain ->
                val path = chain.request().url.encodedPath
                asked += path
                if (path == ACQUIRE) {
                    val sent = Buffer().also { chain.request().body!!.writeTo(it) }.readUtf8()
                    requests += JSONObject(sent).getJSONObject("req")
                }
                val answer = answers[path]
                Response.Builder()
                    .request(chain.request()).protocol(Protocol.HTTP_1_1).code(if (answer == null) 500 else 200).message("-")
                    .body((answer ?: "{}").toResponseBody("application/json".toMediaType()))
                    .build()
            }.build(),
        )
        vm.updateUiStateForTest {
            it.copy(
                config = PersistedAppConfig(
                    serverUrl = "https://music.example.com", authKind = StoredAuthKind.BEARER, authToken = "token",
                ),
            )
        }
        return vm
    }

    private fun TestScope.waitFor(what: String, done: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!done() && System.nanoTime() < end) {
            testScheduler.advanceUntilIdle()
            Thread.sleep(5)
        }
        assertTrue(what, done())
    }

    private fun downloads() = asked.count { it == ACQUIRE }

    private fun MainViewModel.slot() = uiState.value.effectiveTrackAcquireState(song)

    private fun TestScope.accepted(vm: MainViewModel) = waitFor("the answer") {
        (vm.slot() as? TrackAcquireState.InFlight)?.requestId == "req-1"
    }

    private fun arrives(songId: String) = FfiAcquireAndPlayEvent(
        requestId = "req-1", artist = song.artist, title = song.title, recordingMbid = null,
        stage = FfiAcquireAndPlayStage.Ready(
            navidromeSongId = songId, codec = "FLAC", isLossy = false, alreadyOwned = false, backendId = "slskd",
        ),
    )

    @Test
    fun lookingAtTheCatalogDownloadsNothing() = runTest(main) {
        val vm = viewModel()
        vm.openRemoteTrack(song)
        assertEquals("its album", album.id, vm.uiState.value.remoteAlbumDetail?.album?.id)
        vm.openRemoteTrack(song.copy(albumId = null))
        assertNotNull("a song without an album has a page of its own", vm.uiState.value.remoteSongDetail)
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
