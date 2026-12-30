package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.asResponseBody
import okio.Buffer
import okio.ForwardingSource
import okio.buffer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AlbumCurationResultUi
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ServerAnswerException
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.PinDownloadPhase
import org.soulbeet.media.PinDownloadProgress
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

    @get:Rule
    val models = MainViewModelRule(main)

    private fun server() = OkHttpClient.Builder().addInterceptor { chain ->
        val request = chain.request()
        val path = request.url.encodedPath
        asked += path to Buffer().also { request.body?.writeTo(it) }.readUtf8()
        val answer = answers[path]
        held[path]?.await(20, TimeUnit.SECONDS)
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
        val vm = models.own(
            MainViewModel(
                ApplicationProvider.getApplicationContext<Application>(),
                apiClient = SoulbeetApiClient(httpClient = server()),
            ),
        )
        models.started(vm)
        models.signIn(
            vm,
            PersistedAppConfig(
                serverUrl = "https://music.example.com", authKind = StoredAuthKind.BEARER, authToken = "token",
            ),
        )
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
        assertEquals("Couldn’t check the files. Nothing was deleted.", after.notice!!.message)
        assertTrue(asked.none { "drop" in it.first })
    }

    /** The library of this phone. A sync brings [afterSync], and the first [slow] ones nothing new. */
    private class Library(var albums: Set<String>, val afterSync: Set<String> = albums, var slow: Int = 0) :
        CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        @Volatile var syncs = 0
        override suspend fun getAlbum(albumId: String): FfiAlbum? = albumId.takeIf { it in albums }?.let {
            FfiAlbum(
                id = it, name = "Night Garden", artistId = null, artistName = "Hollow Pines", year = null, genre = null,
                songCount = 4L, durationSecs = 500L, coverArtId = null, starred = false, createdAt = null, updatedAt = 0L,
            )
        }

        override suspend fun syncNow(forceFull: Boolean): FfiSyncReport {
            syncs++
            if (syncs > slow) albums = afterSync
            throw FfiException.Http("the rest of the sync is not needed here")
        }
    }

    private val found = AlbumDeleteGuardPreviewUi(
        albumId = "al-1", albumName = "Night Garden", artist = "Hollow Pines", totalTracks = 4, deletableTracks = 4,
        pendingDiscoveryTracks = 0, protectedTracks = 0, hardBlockedTracks = 0, deletableBytes = 1000L,
        otherListeners = emptyList(), ownPlaylists = emptyList(), blockReasons = emptyList(),
    )

    private fun MainViewModel.askToDelete(preview: AlbumDeleteGuardPreviewUi) = updateUiStateForTest {
        it.copy(notice = null, albumDeletion = AlbumDeletionUi(preview.albumId, preview.albumName, preview.artist, preview))
    }

    @Test
    fun aDeletionWhoseAnswerIsLostIsOverWhenTheAlbumIsGone() = runTest(main) {
        val vm = viewModel()
        vm.coreClientProvider = { Library(setOf("al-1", "al-2"), afterSync = setOf("al-2")) }
        vm.askToDelete(found)
        // The server answers with 500, as a proxy does that gives up.
        vm.confirmAlbumDeletion(found)
        assertTrue(vm.uiState.value.albumDeletion!!.busy)
        val after = vm.uiState.first { it.albumDeletion == null && it.notice != null }
        assertEquals("Deleted: Night Garden", after.notice!!.message)
        assertFalse(after.notice!!.isError)
    }

    @Test
    fun anAlbumTheServerNoLongerKnowsIsDeleted() = runTest(main) {
        for (answer in listOf(ServerAnswerException(404), ServerAnswerException(410), ServerAnswerException(409, "unknown_handle"))) {
            val vm = viewModel()
            vm.coreClientProvider = { Library(setOf("al-1"), afterSync = emptySet()) }
            vm.dropAlbumAction = { _, _, _, _ -> Result.failure(answer) }
            vm.askToDelete(found)
            vm.confirmAlbumDeletion(found)
            val after = vm.uiState.first { it.albumDeletion == null && it.notice != null }
            assertEquals("Deleted: Night Garden", after.notice!!.message)
        }
    }

    @Test
    fun aServerThatStillDeletesWhenItsProxyGivesUpGetsTheTimeForIt() = runTest(main) {
        val vm = viewModel()
        val library = Library(setOf("al-1"), afterSync = emptySet(), slow = 3)
        answers[check("al-1")] = checked("al-1", "Night Garden")
        vm.coreClientProvider = { library }
        var sent = 0
        vm.dropAlbumAction = { _, _, _, _ -> Result.failure<AlbumCurationResultUi>(ServerAnswerException(504)).also { sent++ } }
        vm.askToDelete(found)
        vm.confirmAlbumDeletion(found)
        vm.uiState.first { it.albumDeletion?.looking == true }

        // Left, and asked about again.
        vm.dismissAlbumGuardSheet()
        assertNull(vm.uiState.value.albumDeletion)
        val checks = asked.count { it.first == check("al-1") }
        vm.requestAlbumDeletion("al-1", "Night Garden", "Hollow Pines")
        val running = vm.uiState.value.albumDeletion!!
        assertTrue(running.busy && running.looking)
        assertEquals("no second question", checks, asked.count { it.first == check("al-1") })
        vm.confirmAlbumDeletion(found)

        val after = vm.uiState.first { it.albumDeletion == null && it.notice != null }
        assertEquals("Deleted: Night Garden", after.notice!!.message)
        assertEquals(4, library.syncs)
        assertEquals("one request", 1, sent)
    }

    @Test
    fun aDeletionSaysWhatBecameOfTheAlbumAndStartsTheDownloadsThatWait() = runTest(main) {
        val vm = viewModel()
        var starts = 0
        vm.startKeptDownloadsAction = { starts++ }
        vm.coreClientProvider = { Library(setOf("al-1")) }
        fun answer(deleted: List<String>, protected: List<String>) = AlbumCurationResultUi(
            "al-1", "Night Garden", deleted.size, 0, protected.size, 0, deleted, protected, emptyList(),
        )
        for ((result, words) in listOf(
            answer(listOf("s1"), listOf("s2")) to "1 of 2 songs deleted: Night Garden",
            answer(emptyList(), listOf("s1", "s2")) to "Stays in the library, hidden from your mixes: Night Garden",
            answer(listOf("s1", "s2"), emptyList()) to "Deleted: Night Garden",
        )) {
            val before = starts
            vm.dropAlbumAction = { _, _, _, _ -> Result.success(result) }
            vm.askToDelete(found)
            vm.confirmAlbumDeletion(found)
            assertEquals(words, vm.uiState.first { it.notice != null }.notice!!.message)
            waitFor("no download was started") { starts == before + 1 }
        }
    }

    @Test
    fun aDeletionThatFailedIsCheckedAgainAndARefusalSaysWhy() = runTest(main) {
        val vm = viewModel()
        vm.coreClientProvider = { Library(setOf("al-1")) }
        answers[check("al-1")] = checked("al-1", "Night Garden").replace("\"deletable_tracks\": 4", "\"deletable_tracks\": 1")
        vm.askToDelete(found)
        vm.confirmAlbumDeletion(found)
        val open = vm.uiState.first { it.notice != null && it.albumDeletion?.busy == false }
        assertTrue(open.notice!!.isError)
        // The server just told that the album is there, so it can be reached.
        assertEquals("Still in the library. You can try again: Night Garden", open.notice!!.message)
        assertEquals("the old numbers are gone", 1, open.albumDeletion!!.preview!!.deletableTracks)

        vm.dropAlbumAction = { _, _, _, _ -> Result.failure(ServerAnswerException(409, "delete_in_use")) }
        vm.askToDelete(found)
        vm.confirmAlbumDeletion(found)
        val refused = vm.uiState.first { it.notice != null && it.albumDeletion?.busy == false }
        val reason = "This music is in use right now and cannot be deleted yet."
        assertEquals("$reason (Night Garden)", refused.notice!!.message)
        assertEquals(found, refused.albumDeletion!!.preview)
        assertEquals("a refusal needs no second check", 1, asked.count { it.first == check("al-1") })
    }

    @Test
    fun anAlbumThatIsOnlyHiddenIsNeverCalledDeleted() = runTest(main) {
        val vm = viewModel()
        vm.coreClientProvider = { Library(setOf("al-1")) }
        vm.dropAlbumAction = { _, _, _, _ -> Result.failure(ServerAnswerException(504)) }
        answers[check("al-1")] = checked("al-1", "Night Garden")
        val shared = found.copy(deletableTracks = 0, protectedTracks = 4)
        vm.askToDelete(shared)
        val shown = mutableListOf<AlbumDeletionUi?>()
        val watching = backgroundScope.launch(Dispatchers.Unconfined) { vm.uiState.collect { shown += it.albumDeletion } }
        vm.confirmAlbumDeletion(shared)
        val after = vm.uiState.first { it.notice != null && it.albumDeletion?.busy == false }
        watching.cancel()
        assertTrue(shown.any { it?.busy == true })
        assertTrue("$shown", shown.none { it?.looking == true })
        assertEquals("Still in the library. You can try again: Night Garden", after.notice!!.message)
    }

    @Test
    fun aDeletionThatIsLeftGoesOnAndAnswersOnlyItsOwnSheet() = runTest(main) {
        val vm = viewModel()
        vm.coreClientProvider = { Library(setOf("al-1", "al-2")) }
        val answer = CompletableDeferred<Result<AlbumCurationResultUi>>()
        vm.dropAlbumAction = { _, _, _, _ -> answer.await() }
        vm.askToDelete(found)
        vm.confirmAlbumDeletion(found)
        testScheduler.advanceUntilIdle()
        vm.dismissAlbumGuardSheet()
        assertNull("it can be left while it runs", vm.uiState.value.albumDeletion)

        val other = found.copy(albumId = "al-2", albumName = "Glasshouse", artist = "Mira Vale")
        vm.askToDelete(other)
        val asked = vm.uiState.value.albumDeletion
        answer.complete(
            Result.success(
                AlbumCurationResultUi("al-1", "Night Garden", 4, 0, 0, 0, emptyList(), emptyList(), emptyList()),
            ),
        )
        val after = vm.uiState.first { it.notice != null }
        assertEquals("Deleted: Night Garden", after.notice!!.message)
        testScheduler.advanceUntilIdle()
        assertEquals(asked, vm.uiState.value.albumDeletion)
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
            "disambiguation": null, "track_count": 9, "format": "CD",
            "date": "2019-05-10", "barcode": "0012345678905"}]"""
        vm.openAlbumEditions("al-1", "Night Garden", "Hollow Pines")
        val again = vm.uiState.value.albumEditions!!
        assertNull(again.editions)
        assertTrue("the message stays while it tries again", again.failed)
        gate.countDown()
        val found = vm.uiState.first { !it.albumEditions?.editions.isNullOrEmpty() }.albumEditions!!
        assertFalse(found.failed)
        assertEquals(listOf("2019", "GB", "CD"), found.editions!!.single().let { listOf(it.year, it.country, it.format) })
        assertNull(found.editions!!.single().disambiguation)
        val edition = found.editions!!.single()
        assertEquals("2019-05-10" to "0012345678905", edition.date to edition.barcode)
        val album = edition.asAlbum("Hollow Pines")
        assertEquals(listOf("2019-05-10", "GB", "CD"), listOf(album.releaseDate, album.country, album.format))

        vm.dismissAlbumEditions()
        vm.openAlbumEditions("al-1", "Night Garden", "Hollow Pines")
        assertEquals(found, vm.uiState.value.albumEditions)
        assertEquals("one lookup that failed and one that did not", 2, asked.count { it.first == path })
        val input = JSONObject(asked.last { it.first == path }.second).getJSONObject("input")
        assertEquals("Hollow Pines" to "Night Garden", input.getString("artist") to input.getString("title"))
    }

    private fun playlist(id: String, comment: String? = null, kind: String = "user") = FfiPlaylist(
        id = id, name = "Evenings", kind = kind, slug = null, comment = comment, owner = "me",
        songCount = 3L, durationSecs = 550L, coverArtId = null, isSmart = kind != "user", changedAt = null,
        offlinePriority = false, updatedAt = 0L,
    )

    @Test
    fun aWholeAlbumGoesIntoAPlaylistInOneRequest() = runTest(main) {
        val vm = viewModel()
        vm.addSongsToPlaylist("Night Garden", "Hollow Pines", listOf("s1", " ", "s2"))
        val songs = vm.uiState.value.addToPlaylist!!
        assertEquals(listOf("s1", "s2"), songs.songIds)
        vm.addToPlaylist(playlist("pl-1"), songs)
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

    private val refreshPath = "/api/discovery/contextual/refresh"
    private val songsPath = "/api/discovery/contextual-mixes/playlist"

    private fun mix(slug: String) = SoulbeetApiClient().parseContextualMix(
        JSONObject("""{"slug": "$slug", "track_count": 25, "navidrome_playlist_id": "pl-$slug"}"""),
    )

    private fun refreshed(slug: String) = """{"summary": {"slug": "$slug", "kind": "weather", "i18n_key": "", "track_count": 1}}"""

    private fun songs(title: String) =
        """{"tracks": [{"song_id": "s-$title", "title": "$title", "artist": "Hollow Pines", "owned": true}]}"""

    @Test
    fun aPartialPlaylistKeepsTheSongBeingImportedInPlace() = runTest(main) {
        val vm = viewModel()
        vm.ioDispatcher = main
        val saved = CompletableDeferred<Unit>()
        val core = ConnectRemoteControlTest.StubCoreClient(emptyMap())
        val existing = sampleTrack("already", "Existing", "Hollow Pines")
        var playlist = listOf(existing)
        vm.coreClientProvider = {
            object : CoreClient by core {
                override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long =
                    core.enqueueMutation(mutation).also { saved.await() }

                override suspend fun listTracksByPlaylist(playlistId: String) = playlist
            }
        }
        fun mixSays(owned: Boolean) {
            answers[songsPath] = """{"tracks": [{"song_id":"already","title":"Existing","artist":"Hollow Pines","owned":true}, {"song_id": "s1", "title": "Snow Line", "artist": "Hollow Pines",
                "owned": $owned, "seasonal": ${!owned}, "discovery_track_id": ${if (owned) null else "\"d1\""}}]}"""
        }
        suspend fun openAgain(): DecisionSong {
            vm.openMixDetail(mix("winter_holiday"))
            return DecisionSong.of(vm.uiState.first { it.selectedMixDetail?.isLoading == false }.selectedMixDetail!!.tracks.first { it.id == "s1" })
        }
        mixSays(owned = false)
        val song = openAgain()
        assertTrue(song.isSeasonal)
        vm.decisions.decide(song, SongDecision.ADD_TO_LIBRARY)
        waitFor("it was never sent") { core.enqueuedMutations.singleOrNull() is FfiOutboxMutation.Keep }

        // The post-Keep library refresh can finish after the mix opens again.
        assertFalse("the server still imports it", openAgain().let { it.isSeasonal || it.isDiscovery })
        saved.complete(Unit)
        testScheduler.advanceUntilIdle()
        vm.refreshLibrarySnapshot()
        val tracks = vm.uiState.value.selectedMixDetail!!.tracks
        assertEquals(listOf("already", "s1"), tracks.map { it.id })

        // Once the playlist includes the import, a later change can take it out again.
        playlist = listOf(existing, sampleTrack("s1", "Snow Line", "Hollow Pines"))
        vm.refreshLibrarySnapshot()
        assertEquals(playlist, vm.uiState.value.selectedMixDetail!!.tracks)
        playlist = listOf(existing)
        vm.refreshLibrarySnapshot()
        assertEquals(listOf("already"), vm.uiState.value.selectedMixDetail!!.tracks.map { it.id })
    }

    @Test
    fun aSeasonalSongIsNotOfferedAgainWhileTheServerImportsIt() = runTest(main) {
        val vm = viewModel()
        val core = ConnectRemoteControlTest.StubCoreClient(emptyMap())
        vm.coreClientProvider = { core }
        fun mixSays(owned: Boolean) {
            answers[songsPath] = """{"tracks": [{"song_id": "s1", "title": "Snow Line", "artist": "Hollow Pines",
                "owned": $owned, "seasonal": ${!owned}, "discovery_track_id": ${if (owned) null else "\"d1\""}}]}"""
        }
        suspend fun openAgain(): DecisionSong {
            vm.openMixDetail(mix("winter_holiday"))
            return DecisionSong.of(vm.uiState.first { it.selectedMixDetail?.isLoading == false }.selectedMixDetail!!.tracks.single())
        }
        mixSays(owned = false)
        val song = openAgain()
        assertTrue(song.isSeasonal)
        vm.decisions.decide(song, SongDecision.ADD_TO_LIBRARY)
        waitFor("it was never sent") { core.enqueuedMutations.singleOrNull() is FfiOutboxMutation.Keep }

        // The post-Keep library refresh can finish after the mix opens again.
        assertFalse("the server still imports it", openAgain().let { it.isSeasonal || it.isDiscovery })
        vm.refreshLibrarySnapshot()
        val kept = vm.uiState.value.selectedMixDetail!!.tracks.single()
        assertEquals("s1", kept.id)
        assertFalse(kept.isDiscovery)
        mixSays(owned = true)
        assertFalse(openAgain().let { it.isSeasonal || it.isDiscovery })
    }

    @Test
    fun aPlaylistThatBelongsToAMixOpensAsThatMix() = runTest(main) {
        val vm = viewModel()
        val mix = mix("rainy_day")
        vm.updateUiStateForTest { it.copy(contextualMixes = listOf(mix("focus"), mix)) }
        vm.openPlaylistDetail(playlist("pl-rainy_day", "soulbeet:contextual:rainy_day", kind = "moment"))
        assertEquals(mix, vm.uiState.value.selectedMixDetail?.mix)
        assertNull(vm.uiState.value.selectedContainer)
        vm.closeMixDetail()

        vm.openPlaylistDetail(playlist("pl-1", "Quiet songs"))
        assertNull(vm.uiState.value.selectedMixDetail)
        assertEquals("Quiet songs", vm.uiState.value.selectedContainer?.comment)
    }

    @Test
    fun aPlaylistOfTheListenerWithTheNameOfAMixOpensAsItself() = runTest(main) {
        val vm = viewModel()
        val drive = SoulbeetApiClient().parseContextualMix(
            JSONObject("""{"slug": "drive", "title": "Drive Mix", "track_count": 25, "navidrome_playlist_id": "nav-drive"}"""),
        )
        val focus = SoulbeetApiClient().parseContextualMix(JSONObject("""{"slug": "focus", "track_count": 25}"""))
        // As an earlier version stored them, by their name, and as they are stored now.
        val own = listOf(
            playlist("own-drive", null, kind = "moment").copy(name = "Drive Mix", slug = "drive"),
            playlist("own-copy", null).copy(name = "Drive Mix"),
        )
        vm.updateUiStateForTest { it.copy(contextualMixes = listOf(focus, drive), playlists = own) }
        for (playlist in own) {
            vm.openPlaylistDetail(playlist)
            assertNull(playlist.id, vm.uiState.value.selectedMixDetail)
            assertEquals(playlist.id, vm.uiState.value.selectedContainer?.id)
            assertEquals("Drive Mix", vm.uiState.value.selectedContainer?.title)
        }
        assertTrue("Edit, Duplicate and Delete", vm.uiState.value.selectedContainer!!.isStaticUserPlaylist)
        assertEquals(listOf("own-copy"), vm.uiState.value.editableUserPlaylists.map { it.id })

        vm.openPlaylistDetail(playlist("mix:focus", null, kind = "moment").copy(slug = "focus"))
        assertEquals(focus, vm.uiState.value.selectedMixDetail?.mix)
    }

    @Test
    fun aPlaylistOfTheListenerWithTheNameOfAMixPlaysAsItself() {
        val mixes = listOf(mix("drive").copy(title = "Drive Mix"))
        val own = listOf(playlist("own-drive", null).copy(name = "Drive Mix"))
        fun slug(origin: PlaybackOrigin, playlists: List<FfiPlaylist>) =
            resolveActivePlayingMixSlug(true, "s1", origin, "Drive Mix", mixes, playlists)
        assertNull(slug(PlaybackOrigin.Playlist("own-drive"), own))
        assertNull(slug(PlaybackOrigin.UnknownExternal, own))
        assertEquals("drive", slug(PlaybackOrigin.Playlist("pl-drive"), own))
        assertEquals("drive", slug(PlaybackOrigin.UnknownExternal, emptyList()))
    }

    @Test
    fun playingFromOpensTheListenersOwnPlaylistWhenOnlyItsTitleIsKnown() = runTest(main) {
        val vm = viewModel()
        val own = playlist("own-drive", null).copy(name = "Drive Mix")
        fun open(origin: PlaybackOrigin, playlists: List<FfiPlaylist>): AppUiState {
            vm.updateUiStateForTest {
                it.copy(
                    selectedContainer = null, selectedMixDetail = null, playlists = playlists, playbackOrigin = origin,
                    contextualMixes = listOf(mix("drive").copy(title = "Drive Mix")),
                    playback = it.playback.copy(currentTrackId = "s1", sourceLabel = "Drive Mix"),
                )
            }
            vm.navigateFromNowPlayingSource()
            return vm.uiState.value
        }
        assertEquals("own-drive", open(PlaybackOrigin.UnknownExternal, listOf(own)).selectedContainer?.id)
        assertEquals("drive", open(PlaybackOrigin.UnknownExternal, emptyList()).selectedMixDetail?.mix?.slug)
        assertEquals("drive", open(PlaybackOrigin.Mix("drive", "pl-drive"), listOf(own)).selectedMixDetail?.mix?.slug)
    }

    @Test
    fun aCommentAboutSoulbeetIsTheListenersOwn() {
        for (own in listOf("Best of Soulbeet Discovery", "Copied from soulbeet:contextual:drive", "Soulbeet: my songs")) {
            assertEquals(own, listenerComment(" $own "))
        }
        for (mark in listOf(
            "soulbeet:contextual:drive offline_priority", "Auto-managed by Soulbeet discovery (Balanced)",
            "Auto-managed by Soulful discovery (Conservative)", " ", null,
        )) {
            assertNull(mark, listenerComment(mark))
        }
    }

    @Test
    fun theMarkOfAMixIsNotShownOrCopied() = runTest(main) {
        val vm = viewModel()
        for (mark in listOf("soulbeet:contextual:rainy_day", "Soulbeet discovery (Adventurous)")) {
            vm.openPlaylistDetail(playlist("pl-2", mark, kind = "moment"))
            assertNull(mark, vm.uiState.value.selectedContainer!!.comment)
            vm.uiState.first { it.selectedContainer?.isLoading == false }
            assertNull(mark, vm.uiState.value.selectedContainer!!.comment)
        }
    }

    @Test
    fun aPressOnTheRingOfKeptMusicStopsTheDownloadAndKeepsTheCopy() = runTest(main) {
        val vm = viewModel()
        // Finish the library refresh after each stop before setting up the next press.
        vm.ioDispatcher = main
        val target: FfiPinTarget = FfiPinTarget.Playlist("pl-1")
        val calls = ConcurrentLinkedQueue<String>()
        val resumed = CompletableDeferred<Unit>()
        var first = false
        vm.coreClientProvider = {
            object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
                override suspend fun stopPinDownload(target: FfiPinTarget): Boolean = !first.also { calls += "stop" }
                override suspend fun unpin(target: FfiPinTarget): ULong = 1uL.also { calls += "remove" }
                override suspend fun pin(target: FfiPinTarget): List<String> = emptyList<String>().also {
                    calls += "go on"
                    resumed.complete(Unit)
                }
            }
        }
        fun press(phase: PinDownloadPhase?) {
            calls.clear()
            vm.updateUiStateForTest {
                it.copy(
                    pinnedTargets = listOf(FfiPinState(target, 1L)), unpinningTargets = emptySet(),
                    pinningTargets = phase?.let { mapOf(target to PinDownloadProgress(1, 3, it)) }.orEmpty(),
                )
            }
            vm.togglePin(target, "Evenings")
        }
        for (phase in listOf(PinDownloadPhase.QUEUED, PinDownloadPhase.DOWNLOADING)) {
            first = false
            press(phase)
            testScheduler.runCurrent()
            assertEquals("$phase", listOf("stop"), calls.toList())

            first = true
            press(phase)
            testScheduler.runCurrent()
            assertEquals("$phase", listOf("stop", "remove"), calls.toList())
        }
        press(PinDownloadPhase.INCOMPLETE)
        resumed.await()
        assertEquals(listOf("go on"), calls.toList())
    }

    /** The offline copies of this phone, and what was asked for them. */
    private class Copies(val kept: MutableSet<FfiPinTarget>) :
        CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        val calls = ConcurrentLinkedQueue<String>()
        override suspend fun listPinnedTargets() = kept.map { FfiPinState(it, 1L) }
        override suspend fun unpin(target: FfiPinTarget): ULong = 1uL.also { calls += "remove"; kept -= target }
        override suspend fun pin(target: FfiPinTarget): List<String> = emptyList<String>().also { calls += "keep" }
    }

    @Test
    fun aCopyCanBeTakenBackAndIsGivenUpOnlyWhenTheTimeForItIsOver() = runTest(main) {
        val vm = viewModel()
        val target: FfiPinTarget = FfiPinTarget.Playlist("pl-1")
        val copies = Copies(mutableSetOf(target))
        vm.coreClientProvider = { copies }
        fun kept() = vm.uiState.value.pinnedTargets.any { it.target == target }
        fun rest() {
            Thread.sleep(200)
            testScheduler.runCurrent()
        }
        vm.updateUiStateForTest { it.copy(pinnedTargets = listOf(FfiPinState(target, 1L)), pinningTargets = emptyMap()) }

        vm.togglePin(target, "Evenings")
        testScheduler.runCurrent()
        assertFalse(kept())
        assertEquals(UndoMessage.Text(R.string.library_offline_removed_toast, "Evenings"), vm.uiState.value.undoNotice!!.message)
        // The library is read again meanwhile.
        vm.viewModelScope.launch { vm.refreshLibrarySnapshot() }
        rest()
        assertFalse(kept())
        assertEquals(emptyList<String>(), copies.calls.toList())
        vm.undo(vm.uiState.value.undoNotice!!.key)
        rest()
        assertTrue(kept())
        testScheduler.advanceUntilIdle()
        rest()
        assertTrue("it is kept for good", kept())
        assertEquals(emptyList<String>(), copies.calls.toList())

        // The circle takes it back as well.
        vm.togglePin(target, "Evenings")
        testScheduler.runCurrent()
        vm.togglePin(target, "Evenings")
        rest()
        assertTrue(kept())
        assertNull(vm.uiState.value.undoNotice)
        assertEquals(emptyList<String>(), copies.calls.toList())

        vm.togglePin(target, "Evenings")
        waitFor("the copy stays") { "remove" in copies.calls }
        assertFalse(kept())
        assertEquals(listOf("remove"), copies.calls.toList())
    }

    @Test
    fun whoeverClosesTheAppInThatTimeKeepsTheCopy() = runTest(main) {
        val vm = viewModel()
        val store = ViewModelStore().apply { put("vm", vm) }
        val target: FfiPinTarget = FfiPinTarget.Playlist("pl-1")
        val copies = Copies(mutableSetOf(target))
        vm.coreClientProvider = { copies }
        vm.updateUiStateForTest { it.copy(pinnedTargets = listOf(FfiPinState(target, 1L)), pinningTargets = emptyMap()) }
        vm.togglePin(target, "Evenings")
        testScheduler.runCurrent()
        assertEquals(1, vm.uiState.value.unpinningTargets.size)
        store.clear()
        testScheduler.advanceUntilIdle()
        Thread.sleep(300)
        assertEquals(emptyList<String>(), copies.calls.toList())
    }

    @Test
    fun aSlowFirstLoadDoesNotBringBackTheSongsFromBeforeTheRefresh() = runTest(main) {
        val vm = viewModel()
        val slow = CountDownLatch(1)
        held[songsPath] = slow
        answers[songsPath] = songs("Old")
        vm.updateUiStateForTest { it.copy(contextualMixes = listOf(mix("rainy_day"))) }
        vm.openMixDetail(mix("rainy_day"))
        waitUntilAsked(songsPath)

        held.remove(songsPath)
        answers[songsPath] = songs("New")
        answers[refreshPath] = refreshed("rainy_day")
        vm.refreshMix("rainy_day")
        vm.uiState.first { it.notice != null }
        fun shown() = vm.uiState.value.selectedMixDetail!!.tracks.map { it.title }
        assertEquals(listOf("New"), shown())
        slow.countDown()
        waitFor("the first answer never came") { read.count { it == songsPath } == 2 }
        Thread.sleep(200)
        testScheduler.advanceUntilIdle()
        assertEquals(listOf("New"), shown())
    }

    @Test
    fun aRefreshWhoseSongsCannotBeReadIsNotConfirmed() = runTest(main) {
        val vm = viewModel()
        answers[refreshPath] = refreshed("rainy_day")
        val song = buildFallbackFfiTrack("s1", "Moth Lantern", "Hollow Pines", "Night Garden", null, 252000uL)
        vm.updateUiStateForTest {
            it.copy(
                contextualMixes = listOf(mix("rainy_day")),
                selectedMixDetail = MixDetailUi(mix("rainy_day"), listOf(song), isLoading = false),
            )
        }
        vm.refreshMix("rainy_day")
        val after = vm.uiState.first { it.notice != null }
        assertTrue(after.notice!!.message, after.notice!!.isError)
        assertEquals(listOf(song), after.selectedMixDetail!!.tracks)
    }

    @Test
    fun aRefreshOfTheListenerBeforeDoesNotTouchTheOneOfTheNext() = runTest(main) {
        val vm = viewModel()
        val signedIn = vm.uiState.value.config
        val (before, now) = List(2) { CountDownLatch(1) }
        held[refreshPath] = before
        vm.refreshMix("rainy_day")
        waitUntilAsked(refreshPath)
        vm.disconnectSession()
        waitFor("never signed out") { vm.uiState.value.config.authKind == StoredAuthKind.NONE }
        assertNull("the next listener can refresh at once", vm.uiState.value.refreshingMixSlug)

        vm.disconnectSessionJob?.join()
        models.signIn(vm, signedIn)
        held[refreshPath] = now
        vm.refreshMix("focus")
        waitFor("never asked again") { asked.count { it.first == refreshPath } == 2 }
        handOut(refreshPath, before)
        assertEquals("focus", vm.uiState.value.refreshingMixSlug)
        now.countDown()
        vm.uiState.first { it.refreshingMixSlug == null }
    }
}
