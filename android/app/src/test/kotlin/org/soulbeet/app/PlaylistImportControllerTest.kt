package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import kotlinx.coroutines.yield
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.ImportBlocker
import org.soulbeet.app.data.ImportFailure
import org.soulbeet.app.data.ImportRefusal
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.PlaylistReviewUi
import org.soulbeet.app.data.ReviewStage
import org.soulbeet.app.data.ReviewTotals
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.io.IOException

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PlaylistImportControllerTest {
    private val config = PersistedAppConfig(
        serverUrl = "https://music.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "bearer-tok",
        username = "alice",
    )
    private val link = "https://open.spotify.com/playlist/night-walk"
    private val titles = listOf("Moth Lantern", "Wisteria", "Quiet Antenna", "Kiln Weather")

    private val resolved = ArrayDeque<String>()
    private val commits = ArrayDeque<() -> Pair<Int, String>>()
    private val retries = ArrayDeque<Pair<Int, String>>()
    private val sent = mutableListOf<JSONObject>()
    private var folder = "\"/music/alice\""
    private var hold: CompletableDeferred<Unit>? = null

    private val controller = ShareCaptureController(
        SoulbeetApiClient(
            OkHttpClient.Builder().addInterceptor(
                Interceptor { chain ->
                    val path = chain.request().url.encodedPath
                    val body = Buffer().also { chain.request().body?.writeTo(it) }.readUtf8()
                    val (code, answer) = when (path) {
                        "/api/share/resolve" -> 200 to resolved.removeFirst()
                        "/api/folder" -> 200 to folder
                        "/api/playlists/import/commit" -> {
                            sent += JSONObject(body).getJSONObject("req")
                            hold?.let { runBlocking { it.await() } }
                            commits.removeFirst()()
                        }
                        "/api/playlists/import/retry-refused" -> {
                            sent += JSONObject(body).getJSONObject("req")
                            retries.removeFirst()
                        }
                        else -> error("asked for $path")
                    }
                    Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(code).message("")
                        .body(answer.toResponseBody("application/json".toMediaType())).build()
                },
            ).build(),
        ),
    )

    private val review: PlaylistReviewUi get() = controller.state.value.review!!

    private fun preview(
        songs: List<String> = titles,
        checked: Boolean = true,
        change: JSONObject.(Int) -> Unit = { put("match_status", if (it == 0) "in_library" else "missing") },
    ): String {
        val tracks = songs.mapIndexed { i, title ->
            JSONObject().put("index", i).put("artist", "Hollow Pines").put("title", title).apply { change(i) }
        }
        val preview = JSONObject().put("platform", "spotify").put("source_url", link).put("title", "Night Walk")
            .put("library_checked", checked).put("tracks", JSONArray(tracks))
        return JSONObject().put("kind", "collection").put("collection_kind", "playlist").put("preview", preview).toString()
    }

    private fun done(vararg outcomes: String) = JSONObject()
        .put("batch_id", "batch-1").put("playlist_id", "pl-1").put("playlist_name", "Night Walk")
        .put("already_in_library", outcomes.count { it == "in_library" })
        .put("queued_for_download", outcomes.count { it == "queued" })
        .put("already_running", 0)
        .put("refused", outcomes.count { it == "refused" })
        .put("outcomes", JSONArray(outcomes.mapIndexed(::outcome)))

    private fun outcome(position: Int, status: String) = JSONObject().put("position", position).put("status", status)
        .apply { if (status == "refused") put("reason", "download_limit").put("can_retry", true) }

    private fun refusal(code: String) = 409 to
        """{"message":"raw words","code":409,"data":{"ServerError":{"message":"raw words","code":409,"details":{"code":"$code"}}}}"""

    private suspend fun open(answer: String = preview()) {
        resolved += answer
        controller.handleIncomingSharedText(link, config)
    }

    @Test
    fun onlyThePickedSongsAreSentInTheirOrder() = runTest {
        open()
        assertEquals(ReviewTotals(inLibrary = 1, toDownload = 3), review.totals)
        controller.updateReview { it.toggle(1).rename("  Late Walk ") }
        commits += { 200 to done("in_library", "queued", "queued").toString() }
        val end = controller.importSongs(config)!!

        val target = sent.single().getJSONObject("target")
        assertEquals("Late Walk", target.getString("name"))
        assertEquals("Imported from Spotify ($link)", target.getString("comment"))
        val tracks = sent.single().getJSONArray("tracks")
        assertEquals(
            listOf("Moth Lantern", "Quiet Antenna", "Kiln Weather"),
            (0 until tracks.length()).map { tracks.getJSONObject(it).getString("title") },
        )
        assertFalse("the sheet shows the result", end.unseen)
        assertEquals(ReviewStage.RESULT, review.stage)
        assertEquals(3, review.result!!.started)
    }

    @Test
    fun aSecondPressWhileItImportsSendsNothing() = runTest {
        open()
        val gate = CompletableDeferred<Unit>().also { hold = it }
        commits += { 200 to done("in_library", "queued", "queued", "queued").toString() }
        val first = async { controller.importSongs(config) }
        yield()
        assertEquals(ReviewStage.IMPORTING, review.stage)
        val second = async { controller.importSongs(config) }
        yield()
        gate.complete(Unit)
        first.await()
        assertNull(second.await())
        assertEquals(1, sent.size)
    }

    @Test
    fun anImportGoesOnAfterItsSheetIsClosedAndSaysSo() = runTest {
        open()
        val gate = CompletableDeferred<Unit>().also { hold = it }
        commits += { 200 to done("in_library", "queued", "queued", "refused").toString() }
        val import = async { controller.importSongs(config) }
        yield()
        controller.dismiss()
        gate.complete(Unit)
        val end = import.await()!!
        assertTrue(end.unseen)
        assertEquals(1, end.answer.getOrThrow().refused)
        assertFalse(controller.state.value.isOpen)
        assertNull(controller.state.value.review)
    }

    @Test
    fun aLostAnswerIsAskedForAgainWithTheSameRequest() = runTest {
        open()
        commits += { throw IOException("connection reset") }
        controller.importSongs(config)
        assertEquals(ImportFailure.NO_ANSWER, review.trouble)
        val before = review
        controller.updateReview { it.toggle(1).rename("Other") }
        assertEquals("nothing changes until the answer is known", before, review)

        commits += { 504 to "<html>gateway</html>" }
        controller.importSongs(config)
        commits += { 200 to done("in_library", "queued", "queued", "queued").toString() }
        controller.importSongs(config)
        assertEquals(1, sent.map { it.toString() }.toSet().size)
        assertEquals(ReviewStage.RESULT, review.stage)
    }

    @Test
    fun aTakenNameKeepsThePicksAndTheNextTryIsItsOwnImport() = runTest {
        open()
        controller.updateReview { it.toggle(3) }
        commits += { refusal("playlist_name_taken") }
        controller.importSongs(config)
        assertEquals(ImportBlocker.NAME_TAKEN, review.blocker)
        assertNull("the same name is not sent again", controller.importSongs(config))

        controller.updateReview { it.rename("Night Walk 2") }
        assertNull(review.blocker)
        commits += { 200 to done("in_library", "queued", "queued").toString() }
        controller.importSongs(config)
        assertEquals(setOf(0, 1, 2), review.chosen)
        assertNotEquals(sent[0].getString("request_id"), sent[1].getString("request_id"))
    }

    @Test
    fun aLibraryThatWasAwayIsLookedAtAgainAndLeftOutSongsStayOut() = runTest {
        open(preview(songs = listOf("Wisteria", "Moth Lantern", "Wisteria"), checked = false))
        assertEquals(ImportBlocker.LIBRARY_UNCHECKED, review.blocker)
        controller.updateReview { it.toggle(2).rename("Mine") }
        resolved += preview(songs = listOf("Low Water", "Wisteria", "Moth Lantern", "Wisteria"))
        controller.checkReviewAgain(config)
        assertNull(review.blocker)
        assertEquals("Mine", review.name)
        assertEquals("only the second Wisteria was left out", setOf(0, 1, 2), review.chosen)
    }

    @Test
    fun aMissingFolderStopsTheImportUntilThereIsOne() = runTest {
        folder = "null"
        open()
        assertEquals(ImportBlocker.FOLDER, review.blocker)
        folder = "\"/music/alice\""
        controller.checkReviewAgain(config)
        assertNull(review.blocker)
        assertTrue("the link is not read again for that", resolved.isEmpty())
    }

    @Test
    fun aRefusedSongIsTriedAgainAtItsPlace() = runTest {
        open()
        commits += { 200 to done("in_library", "refused", "queued", "refused").toString() }
        controller.importSongs(config)
        controller.updateReview { it.openRefused() }
        assertEquals(listOf("Wisteria", "Kiln Weather"), review.result!!.refusedSongs.map { it.track.title })
        assertEquals(ImportRefusal.DOWNLOAD_LIMIT, review.result!!.refusedSongs[0].reason)

        controller.updateReview { it.toggle(1) }
        retries += 200 to JSONArray(listOf(outcome(3, "queued"))).toString()
        controller.retryRefusedSongs(config)
        assertEquals("batch-1", sent.last().getString("batch_id"))
        val track = sent.last().getJSONArray("tracks").getJSONObject(0)
        assertEquals(3, track.getInt("position"))
        assertEquals("Kiln Weather", track.getString("title"))
        assertEquals(ReviewStage.REFUSED, review.stage)
        assertEquals(2 to 1, review.result!!.queued to review.result!!.refused)

        controller.updateReview { it.toggle(1) }
        retries += refusal("unknown_handle")
        controller.retryRefusedSongs(config)
        assertFalse("the server forgot the import", review.result!!.canRetry)
    }

    @Test
    fun anOlderServerOnlyCounts() = runTest {
        open()
        val old = done("in_library", "queued", "queued", "refused").apply { remove("outcomes") }
        commits += { 200 to old.toString() }
        controller.importSongs(config)
        val result = review.result!!
        assertEquals(4 to 1, result.total to result.refused)
        assertTrue(result.refusedSongs.isEmpty())
        assertFalse(result.canRetry)
    }

    @Test
    fun aPossibleMatchCountsAsADownloadAndAnUnansweredSongAsNeither() = runTest {
        open(
            preview {
                put("match_status", if (it == 0) "fuzzy" else "missing")
                if (it == 1) put("lookup_failed", true)
            },
        )
        assertEquals(ReviewTotals(toDownload = 3, possible = 1, unchecked = 1), review.totals)
    }

    @Test
    fun aPastedLinkThatCannotBeReadStaysInItsField() = runTest {
        controller.openImport()
        controller.changeLink("https://example.com/none")
        resolved += "not json"
        withContext(Dispatchers.Default) { controller.retryResolve(config) }
        val state = controller.state.value
        assertTrue(state.isEditingLink)
        assertEquals("https://example.com/none", state.rawText)
        assertEquals(ImportFailure.OTHER, state.linkFailure)
        controller.changeLink(link)
        assertNull(controller.state.value.linkFailure)
    }
}
