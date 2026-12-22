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
import okhttp3.ResponseBody.Companion.asResponseBody
import okio.Buffer
import okio.ForwardingSource
import okio.buffer
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiPlaylist
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en")
class AlbumMenuViewModelTest {
    private val main = StandardTestDispatcher()
    private val answers = ConcurrentHashMap<String, String>()
    private val held = ConcurrentHashMap<String, CountDownLatch>()
    private val asked = ConcurrentLinkedQueue<Pair<String, String>>()
    private val read = ConcurrentLinkedQueue<String>()

    @Before
    fun setUp() = Dispatchers.setMain(main)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun server() = OkHttpClient.Builder().addInterceptor { chain ->
        val request = chain.request()
        val path = request.url.encodedPath
        asked += path to Buffer().also { request.body?.writeTo(it) }.readUtf8()
        held[path]?.await(20, TimeUnit.SECONDS)
        val answer = answers[path]
        Response.Builder()
            .request(request).protocol(Protocol.HTTP_1_1).code(if (answer == null) 500 else 200).message("-")
            .body(
                object : ForwardingSource(Buffer().writeUtf8(answer ?: "{}")) {
                    override fun close() {
                        super.close()
                        read += path
                    }
                }.buffer().asResponseBody("application/json".toMediaType()),
            )
            .build()
    }.build()

    private fun TestScope.waitFor(what: String, done: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!done() && System.nanoTime() < end) {
            testScheduler.advanceUntilIdle()
            Thread.sleep(5)
        }
        assertTrue(what, done())
    }

    private fun TestScope.waitUntilAsked(path: String) = waitFor("never asked for $path") { asked.any { it.first == path } }

    /** Lets a held answer go and gives the app time to use it, so that one that comes too late would show. */
    private fun TestScope.handOut(path: String, gate: CountDownLatch) {
        gate.countDown()
        waitFor("nobody read $path") { path in read }
        Thread.sleep(200)
        testScheduler.advanceUntilIdle()
    }

    private suspend fun viewModel(): MainViewModel {
        val vm = MainViewModel(
            ApplicationProvider.getApplicationContext<Application>(),
            apiClient = SoulbeetApiClient(httpClient = server()),
        )
        vm.uiState.first { !it.isBooting }
        // The saved settings arrive on their own and would sign the test out again.
        ApplicationProvider.getApplicationContext<SoulbeetApplication>().preferencesStore.setOledMode(true)
        vm.uiState.first { it.config.oledMode }
        vm.updateUiStateForTest {
            it.copy(
                config = PersistedAppConfig(
                    serverUrl = "https://music.example.com", authKind = StoredAuthKind.BEARER, authToken = "token",
                ),
            )
        }
        return vm
    }

    private fun check(album: String) = "/api/curation/album-guard-preview/$album"

    private fun checked(album: String, name: String) = """
        {"album_id": "$album", "album_name": "$name", "artist": "Hollow Pines", "total_tracks": 4,
         "deletable_tracks": 4, "pending_discovery_tracks": 0, "protected_tracks": 0, "hard_blocked_tracks": 0,
         "deletable_bytes": 1000, "other_listeners": [], "own_playlists": [], "block_reasons": []}
    """

    @Test
    fun theDeletionIsShownAtOnceAndOffersNothingBeforeTheAlbumIsChecked() = runTest(main) {
        val vm = viewModel()
        val gate = CountDownLatch(1)
        held[check("al-1")] = gate
        answers[check("al-1")] = checked("al-1", "Night Garden")
        vm.requestAlbumDeletion("al-1", "Night Garden", "Hollow Pines")
        assertEquals(AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines"), vm.uiState.value.albumDeletion)
        gate.countDown()
        val checked = vm.uiState.first { it.albumDeletion?.preview != null }.albumDeletion!!
        assertEquals(4, checked.preview!!.deletableTracks)
        assertTrue("nothing is deleted before the listener confirms", asked.none { "drop" in it.first })
    }

    @Test
    fun anAnswerThatComesAfterCancelOrAboutAnotherAlbumOffersNoDeletion() = runTest(main) {
        val vm = viewModel()
        val late = CountDownLatch(1)
        held[check("al-1")] = late
        answers[check("al-1")] = checked("al-1", "Night Garden")
        answers[check("al-2")] = checked("al-2", "Glasshouse")
        vm.requestAlbumDeletion("al-1", "Night Garden", "Hollow Pines")
        waitUntilAsked(check("al-1"))
        vm.dismissAlbumGuardSheet()
        vm.requestAlbumDeletion("al-2", "Glasshouse", "Mira Vale")
        vm.uiState.first { it.albumDeletion?.preview != null }
        handOut(check("al-1"), late)
        assertEquals("al-2", vm.uiState.value.albumDeletion?.preview?.albumId)

        answers[check("al-3")] = checked("al-1", "Night Garden")
        vm.requestAlbumDeletion("al-3", "Low Water", "Tidal Glass")
        vm.uiState.first { it.albumDeletion == null }
    }

    @Test
    fun aSongIsAskedForAtOnceAndOnlyItsOwnAnswerOffersToRemoveIt() = runTest(main) {
        fun check(song: String) = "/api/curation/guard-preview/$song"
        val vm = viewModel()
        val (late, gate) = List(2) { CountDownLatch(1) }
        held[check("s1")] = late
        held[check("s2")] = gate
        for (id in listOf("s1", "s2")) {
            answers[check(id)] = """{"song_id": "$id", "is_pending_discovery": false, "can_delete": true, "sole_owner": true}"""
        }
        vm.requestLibraryTrackRemoval("s1", "Cold Frame", "Hollow Pines")
        assertEquals(SongRemovalUi("s1", "Cold Frame", "Hollow Pines"), vm.uiState.value.songRemoval)
        waitUntilAsked(check("s1"))
        vm.dismissGuardSheet()
        assertNull(vm.uiState.value.songRemoval)

        vm.requestLibraryTrackRemoval("s2", "Low Water", "Tidal Glass")
        handOut(check("s1"), late)
        assertEquals(SongRemovalUi("s2", "Low Water", "Tidal Glass"), vm.uiState.value.songRemoval)
        gate.countDown()
        val checked = vm.uiState.first { it.songRemoval?.preview != null }.songRemoval!!
        assertEquals("s2", checked.preview!!.songId)
        assertTrue(checked.preview!!.canDelete)
    }

    @Test
    fun aCheckThatFailsClosesTheDeletionAndSaysThatNothingIsDeleted() = runTest(main) {
        val vm = viewModel()
        vm.requestAlbumDeletion("al-1", "Night Garden", "Hollow Pines")
        val after = vm.uiState.first { it.notice != null }
        assertNull(after.albumDeletion)
        assertTrue(after.notice!!.isError)
        assertEquals("Couldn’t check the album. Nothing was deleted.", after.notice!!.message)
        assertTrue(asked.none { "drop" in it.first })
    }

    @Test
    fun theEditionsOfAnAlbumAreAskedForOnceAndAFailureCanBeTriedAgain() = runTest(main) {
        val vm = viewModel()
        val path = "/api/metadata/editions"
        vm.openAlbumEditions("al-1", "Night Garden", "Hollow Pines")
        val failed = vm.uiState.first { it.albumEditions?.failed == true }.albumEditions!!
        assertEquals(emptyList<Any>(), failed.editions)

        val gate = CountDownLatch(1)
        held[path] = gate
        answers[path] = """[{"id": "r1", "title": "Night Garden", "year": "2019", "country": "GB",
            "disambiguation": null, "track_count": 9, "format": "CD"}]"""
        vm.openAlbumEditions("al-1", "Night Garden", "Hollow Pines")
        val again = vm.uiState.value.albumEditions!!
        assertNull(again.editions)
        assertTrue("the message stays while it tries again", again.failed)
        gate.countDown()
        val found = vm.uiState.first { !it.albumEditions?.editions.isNullOrEmpty() }.albumEditions!!
        assertFalse(found.failed)
        assertEquals(listOf("2019", "GB", "CD"), found.editions!!.single().let { listOf(it.year, it.country, it.format) })
        assertNull(found.editions!!.single().disambiguation)

        vm.dismissAlbumEditions()
        vm.openAlbumEditions("al-1", "Night Garden", "Hollow Pines")
        assertEquals(found, vm.uiState.value.albumEditions)
        assertEquals("one lookup that failed and one that did not", 2, asked.count { it.first == path })
        val input = JSONObject(asked.last { it.first == path }.second).getJSONObject("input")
        assertEquals("Hollow Pines" to "Night Garden", input.getString("artist") to input.getString("title"))
    }

    @Test
    fun aWholeAlbumGoesIntoAPlaylistInOneRequest() = runTest(main) {
        val vm = viewModel()
        vm.addSongsToPlaylist("Night Garden", "Hollow Pines", listOf("s1", " ", "s2"))
        val songs = vm.uiState.value.addToPlaylist!!
        assertEquals(listOf("s1", "s2"), songs.songIds)
        val playlist = FfiPlaylist(
            id = "pl-1", name = "Evenings", kind = "user", slug = null, comment = null, owner = "me",
            songCount = 3L, durationSecs = 550L, coverArtId = null, isSmart = false, changedAt = null,
            offlinePriority = false, updatedAt = 0L,
        )
        vm.addToPlaylist(playlist, songs)
        vm.uiState.first { it.notice != null }
        val sent = asked.filter { "playlist" in it.first }
        assertEquals(1, sent.size)
        assertTrue(sent.single().second, sent.single().second.contains("""["s1","s2"]"""))
    }

    @Test
    fun aMixThatCannotBeRefreshedKeepsItsSongsAndSaysSo() = runTest(main) {
        val vm = viewModel()
        val song = buildFallbackFfiTrack("s1", "Moth Lantern", "Hollow Pines", "Night Garden", null, 252000uL)
        val mix = SoulbeetApiClient().parseContextualMix(JSONObject("""{"slug": "rainy_day", "track_count": 25}"""))
        vm.updateUiStateForTest {
            it.copy(contextualMixes = listOf(mix), selectedMixDetail = MixDetailUi(mix, listOf(song), isLoading = false))
        }
        vm.refreshMix("rainy_day")
        assertEquals("rainy_day", vm.uiState.value.refreshingMixSlug)
        vm.refreshMix("rainy_day")
        val after = vm.uiState.first { it.notice != null }
        assertTrue(after.notice!!.isError)
        assertEquals(listOf(song), after.selectedMixDetail!!.tracks)
        vm.uiState.first { it.refreshingMixSlug == null }
        val sent = asked.filter { it.first == "/api/discovery/contextual/refresh" }
        assertEquals("""{"slug":"rainy_day"}""", sent.single().second)
    }

    @Test
    fun aRefreshedMixShowsItsNewSongs() = runTest(main) {
        val vm = viewModel()
        answers["/api/discovery/contextual/refresh"] =
            """{"summary": {"slug": "rainy_day", "kind": "weather", "i18n_key": "", "track_count": 30}}"""
        answers["/api/discovery/contextual-mixes/playlist"] = """{"tracks": [
            {"song_id": "s2", "title": "Wisteria", "artist": "Hollow Pines", "owned": true}]}"""
        val mix = SoulbeetApiClient().parseContextualMix(JSONObject("""{"slug": "rainy_day", "track_count": 25}"""))
        vm.updateUiStateForTest {
            it.copy(contextualMixes = listOf(mix), selectedMixDetail = MixDetailUi(mix, isLoading = false))
        }
        vm.refreshMix("rainy_day")
        val after = vm.uiState.first { it.notice != null }
        assertFalse(after.notice!!.isError)
        assertEquals(listOf("Wisteria"), after.selectedMixDetail!!.tracks.map { it.title })
        assertEquals(30, after.selectedMixDetail!!.mix.trackCount)
        assertEquals(30, after.contextualMixes.single().trackCount)
    }
}
