package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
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
import org.soulbeet.app.data.PlaylistImportEnd
import org.soulbeet.app.data.PlaylistReviewUi
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.ReviewStage
import org.soulbeet.app.data.ReviewTotals
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import java.io.IOException
import java.net.ConnectException
import java.net.UnknownHostException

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
    private val retries = ArrayDeque<() -> Pair<Int, String>>()
    private val sent = mutableListOf<JSONObject>()
    private var folder = "\"/music/alice\""
    private var hold: CompletableDeferred<Unit>? = null

    /** Holds the next link only. */
    private var holdLink: CompletableDeferred<Unit>? = null

    private val controller = ShareCaptureController(
        SoulbeetApiClient(
            OkHttpClient.Builder().addInterceptor(
                Interceptor { chain ->
                    val path = chain.request().url.encodedPath
                    val body = Buffer().also { chain.request().body?.writeTo(it) }.readUtf8()
                    val (code, answer) = when (path) {
                        "/api/share/resolve" -> {
                            val answer = resolved.removeFirst()
                            holdLink?.also { holdLink = null }?.let { runBlocking { it.await() } }
                            200 to answer
                        }
                        "/api/folder" -> 200 to folder
                        "/api/playlists/import/commit" -> {
                            sent += JSONObject(body).getJSONObject("req")
                            hold?.let { runBlocking { it.await() } }
                            commits.removeFirst()()
                        }
                        "/api/playlists/import/retry-refused" -> {
                            sent += JSONObject(body).getJSONObject("req")
                            hold?.let { runBlocking { it.await() } }
                            retries.removeFirst()()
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

    private val state get() = controller.state.value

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
        controller.updateReview { it.toggle(0).toggle(0).rename("Night Walk ") }
        assertEquals("only another name is free", ImportBlocker.NAME_TAKEN, review.blocker)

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
        retries += { 200 to JSONArray(listOf(outcome(3, "queued"))).toString() }
        controller.retryRefusedSongs(config)
        assertEquals("batch-1", sent.last().getString("batch_id"))
        val track = sent.last().getJSONArray("tracks").getJSONObject(0)
        assertEquals(3, track.getInt("position"))
        assertEquals("Kiln Weather", track.getString("title"))
        assertEquals(ReviewStage.REFUSED, review.stage)
        assertEquals(2 to 1, review.result!!.queued to review.result!!.refused)

        controller.updateReview { it.toggle(1) }
        retries += { refusal("unknown_handle") }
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
    fun everySongCountsOnceInTheTotals() = runTest {
        open(
            preview {
                put("match_status", if (it == 0) "fuzzy" else "missing")
                if (it == 1) put("lookup_failed", true)
            },
        )
        assertEquals(ReviewTotals(toDownload = 2, toCheck = 1, unchecked = 1), review.totals)
    }

    @Test
    fun aPastedLinkThatCannotBeReadStaysInItsField() = runTest {
        controller.openImport()
        controller.changeLink("https://example.com/none")
        resolved += "not json"
        withContext(Dispatchers.Default) { controller.retryResolve(config) }
        assertTrue(state.isEditingLink)
        assertEquals("https://example.com/none", state.rawText)
        assertEquals(ImportFailure.OTHER, state.linkFailure)
        controller.changeLink(link)
        assertNull(state.linkFailure)
    }

    @Test
    fun aPastedLinkToOneSongStaysInItsFieldAndASharedOneOpensTheSong() = runTest {
        val song = """{"kind":"track","platform":"spotify","source_url":"$link","artist":"Hollow Pines","title":"Wisteria"}"""
        controller.openImport()
        controller.changeLink(link)
        resolved += song
        controller.retryResolve(config)
        assertTrue(state.isEditingLink)
        assertEquals(link to ImportFailure.UNUSABLE, state.rawText to state.linkFailure)
        assertNull(state.resolved)

        open(song)
        assertFalse(state.isEditingLink)
        assertEquals("Wisteria", (state.resolved as ResolvedShareUrlUi.Track).title)
    }

    /** Asks for a link, does [meanwhile] before its answer comes, then lets it come. */
    private suspend fun lateAnswer(meanwhile: suspend () -> Unit) = coroutineScope {
        val gate = CompletableDeferred<Unit>().also { holdLink = it }
        resolved += preview(songs = listOf("Too late"))
        val first = async { controller.handleIncomingSharedText(link, config) }
        while (resolved.isNotEmpty()) yield()
        meanwhile()
        gate.complete(Unit)
        first.await()
    }

    @Test
    fun aLateAnswerForAnEarlierLinkIsDropped() = runTest {
        lateAnswer {
            resolved += preview()
            controller.handleIncomingSharedText("$link-2", config)
        }
        assertEquals("$link-2", state.rawText)
        assertEquals(titles, review.collection.tracks.map { it.title })
    }

    @Test
    fun aLateAnswerForTheSameLinkSharedTwiceIsDropped() = runTest {
        lateAnswer { open() }
        assertEquals(titles, review.collection.tracks.map { it.title })
    }

    @Test
    fun aLateAnswerDoesNotOpenAClosedSheetAgain() = runTest {
        lateAnswer { controller.dismiss() }
        assertEquals(ShareCaptureUiState(), state)
    }

    @Test
    fun aReviewPutAsideKeepsItsNameAndPicksUntilAnotherLink() = runTest {
        open()
        controller.updateReview { it.rename("Mine").toggle(1) }
        controller.putAside()
        assertFalse(state.isOpen)
        controller.openImport()
        assertTrue(state.isOpen)
        assertEquals("Mine" to setOf(0, 2, 3), review.name to review.chosen)

        controller.putAside()
        controller.handleIncomingSharedText(link, config)
        assertEquals("the same link again", "Mine", review.name)

        controller.putAside()
        resolved += preview()
        controller.handleIncomingSharedText("$link-2", config)
        assertEquals("Night Walk", review.name)

        controller.dismiss()
        controller.openImport()
        assertTrue("closed for good", state.isEditingLink)
        assertNull(state.review)
    }

    /** An import that ends while its sheet is put aside. */
    private suspend fun endAside(answer: () -> Pair<Int, String>): PlaylistImportEnd = coroutineScope {
        open()
        val gate = CompletableDeferred<Unit>().also { hold = it }
        commits += answer
        val import = async { controller.importSongs(config) }
        while (sent.isEmpty()) yield()
        controller.putAside()
        gate.complete(Unit)
        hold = null
        import.await()!!
    }

    @Test
    fun anImportPutAsideComesBackOnlyWhenItFailed() = runTest {
        assertTrue(endAside { 200 to done("in_library", "queued", "queued", "queued").toString() }.unseen)
        assertNull(state.review)

        sent.clear()
        val failed = endAside { refusal("playlist_name_taken") }
        assertTrue(failed.unseen)
        assertNull(failed.kept)
        controller.openImport()
        assertEquals(ImportBlocker.NAME_TAKEN, review.blocker)
    }

    @Test
    fun anImportPutAsideBehindAResultComesBackWhenItFailed() = runTest {
        importWithOneRefused()
        controller.dismiss()
        sent.clear()
        resolved += preview()
        controller.handleIncomingSharedText("$link-2", config)
        val gate = CompletableDeferred<Unit>().also { hold = it }
        commits += { refusal("playlist_name_taken") }
        val import = async { controller.importSongs(config) }
        while (sent.isEmpty()) yield()
        controller.putAside()
        controller.openKept()
        gate.complete(Unit)
        assertTrue(import.await()!!.unseen)
        assertEquals("the result stays", ReviewStage.RESULT, review.stage)
        controller.dismiss()
        controller.openImport()
        assertEquals(ImportBlocker.NAME_TAKEN, review.blocker)
        assertEquals("$link-2", state.rawText)
    }

    @Test
    fun aReviewPutAsideOutlivesTheResultOfAnotherImport() = runTest {
        importWithOneRefused()
        controller.dismiss()
        resolved += preview()
        controller.handleIncomingSharedText("$link-2", config)
        controller.updateReview { it.rename("Mine").toggle(1) }
        for (close in listOf(controller::dismiss, controller::putAside)) {
            controller.putAside()
            controller.openKept()
            assertEquals(ReviewStage.RESULT, review.stage)
            close()
            assertFalse(state.isOpen)
            controller.openImport()
            assertEquals("Mine" to setOf(0, 2, 3), review.name to review.chosen)
        }

        controller.putAside()
        controller.openKept()
        controller.handleIncomingSharedText("$link-2", config)
        assertEquals("the same link again", "Mine", review.name)

        controller.putAside()
        controller.openKept()
        open()
        controller.dismiss()
        controller.openImport()
        assertNull("another link took its place", state.review)
    }

    @Test
    fun aLinkInItsFieldIsKeptUntilTheSheetIsClosedForGood() = runTest {
        controller.openImport()
        controller.changeLink(link)
        controller.putAside()
        assertFalse(state.isOpen)
        controller.openImport()
        assertEquals(link to true, state.rawText to state.isEditingLink)

        controller.putAside()
        controller.forget()
        assertEquals("the next listener", ShareCaptureUiState(), state)

        controller.openImport()
        controller.changeLink(link)
        controller.dismiss()
        controller.openImport()
        assertEquals("", state.rawText)
    }

    @Test
    fun aLinkInItsFieldOutlivesTheResultOpenedAboveIt() = runTest {
        importWithOneRefused()
        controller.dismiss()
        controller.openImport()
        controller.changeLink("$link-2")
        controller.openKept()
        controller.putAside()
        controller.openImport()
        assertEquals("$link-2" to true, state.rawText to state.isEditingLink)
    }

    private suspend fun importWithOneRefused() {
        open()
        commits += { 200 to done("in_library", "refused", "queued", "queued").toString() }
        controller.importSongs(config)
    }

    @Test
    fun aRefusedSongOutlivesTheSheet() = runTest {
        importWithOneRefused()
        controller.updateReview { it.openRefused() }
        controller.dismiss()
        controller.openImport()
        assertTrue(state.isEditingLink)
        assertEquals("Wisteria", state.offered!!.result.refusedSongs.single().track.title)

        controller.dropKept()
        assertNull(state.kept)
        controller.bringBackKept()
        controller.openKept()
        assertEquals(ReviewStage.RESULT, review.stage)
        controller.updateReview { it.openRefused() }
        retries += { 200 to JSONArray(listOf(outcome(1, "queued"))).toString() }
        assertNull(controller.retryRefusedSongs(config))
        assertNull("every song started", state.kept)

        controller.dismiss()
        controller.openImport()
        assertNull(state.offered)
    }

    @Test
    fun anotherTryThatEndsAfterClosingIsKeptToo() = runTest {
        importWithOneRefused()
        controller.updateReview { it.openRefused() }
        val gate = CompletableDeferred<Unit>().also { hold = it }
        val library = outcome(1, "refused").put("reason", "library_check")
        retries += { 200 to JSONArray(listOf(library)).toString() }
        val retry = async { controller.retryRefusedSongs(config) }
        while (sent.size < 2) yield()
        controller.dismiss()
        gate.complete(Unit)
        val told = retry.await()!!
        assertEquals(ImportRefusal.LIBRARY_CHECK, told.result.refusedSongs.single().reason)
        assertEquals(told, state.kept)
    }

    /** Imports, closes the sheet while refused songs are tried again and opens it at the link. */
    private suspend fun duringARetry(answer: List<JSONObject>, meanwhile: () -> Unit) = coroutineScope {
        open()
        commits += { 200 to done("in_library", "refused", "refused", "queued").toString() }
        controller.importSongs(config)
        controller.updateReview { it.openRefused() }
        val gate = CompletableDeferred<Unit>().also { hold = it }
        retries += { 200 to JSONArray(answer).toString() }
        val retry = async { controller.retryRefusedSongs(config) }
        while (sent.size < 2) yield()
        controller.dismiss()
        controller.openImport()
        meanwhile()
        gate.complete(Unit)
        retry.await()
    }

    @Test
    fun undoGivesBackWhatWasDismissedAndNotWhatTheSheetOpenedWith() = runTest {
        duringARetry(listOf(outcome(1, "queued"), outcome(2, "refused"))) {}
        assertEquals(2 to 1, state.offered!!.result.refused to state.kept!!.result.refused)
        val shown = state.kept
        controller.dropKept()
        controller.bringBackKept()
        assertEquals(shown, state.kept)
    }

    @Test
    fun aTryThatEndsAfterDismissingTellsNothingAndIsLearned() = runTest {
        val told = duringARetry(listOf(outcome(1, "queued"), outcome(2, "refused"))) { controller.dropKept() }
        assertNull(told)
        assertNull(state.kept)
        controller.bringBackKept()
        assertEquals(1, state.kept!!.result.refused)
    }

    @Test
    fun nothingIsLeftToUndoWhenEveryDismissedSongStarted() = runTest {
        duringARetry(listOf(outcome(1, "queued"), outcome(2, "queued"))) { controller.dropKept() }
        assertNull(state.dismissed)
        controller.bringBackKept()
        assertNull(state.kept)
    }

    @Test
    fun theReasonOfARefusedTryGoesWithWhatComesNext() = runTest {
        importWithOneRefused()
        controller.updateReview { it.openRefused() }
        val changes = listOf<(PlaylistReviewUi) -> PlaylistReviewUi>(
            { it.toggle(1).toggle(1) },
            { it.backToResult().openRefused() },
        )
        for (change in changes) {
            retries += { refusal("navidrome_unreachable") }
            controller.retryRefusedSongs(config)
            assertEquals(ImportFailure.LIBRARY_AWAY, review.trouble)
            controller.updateReview(change)
            assertNull(review.trouble)
        }
        val gate = CompletableDeferred<Unit>().also { hold = it }
        retries += { refusal("navidrome_unreachable") }
        val retry = async { controller.retryRefusedSongs(config) }
        while (review.stage != ReviewStage.RETRYING) yield()
        assertNull("while it is tried again", review.trouble)
        gate.complete(Unit)
        retry.await()
        assertEquals(ImportFailure.LIBRARY_AWAY, review.trouble)
    }

    @Test
    fun aSongRefusedAgainSaysSoUntilSomethingChanges() = runTest {
        importWithOneRefused()
        controller.updateReview { it.openRefused() }
        retries += { 200 to JSONArray(listOf(outcome(1, "refused"))).toString() }
        assertNull("the sheet says it", controller.retryRefusedSongs(config))
        assertEquals(1, review.stillRefused)
        controller.updateReview { it.toggle(1) }
        assertEquals(0, review.stillRefused)
    }

    @Test
    fun nothingOfOneListenerIsKeptForTheNext() = runTest {
        importWithOneRefused()
        controller.dismiss()
        controller.forget()
        assertEquals(ShareCaptureUiState(), state)

        sent.clear()
        open()
        val gate = CompletableDeferred<Unit>().also { hold = it }
        commits += { 200 to done("refused").toString() }
        val import = async { controller.importSongs(config) }
        while (sent.isEmpty()) yield()
        controller.forget()
        gate.complete(Unit)
        assertNull(import.await())
        assertEquals("an answer after signing out", ShareCaptureUiState(), state)
    }

    @Test
    fun aServerThatWasNeverReachedLeavesTheReviewOpen() = runTest {
        open()
        commits += { throw UnknownHostException("music.example.com") }
        controller.importSongs(config)
        assertEquals(ImportFailure.UNREACHABLE to false, review.trouble to review.locked)

        controller.updateReview { it.rename("Mine") }
        commits += { throw ConnectException().apply { addSuppressed(IOException("connection reset")) } }
        controller.importSongs(config)
        assertEquals("the attempt before it may have been sent", ImportFailure.NO_ANSWER, review.trouble)
        commits += { throw ConnectException() }
        controller.importSongs(config)
        assertEquals("so may the first request", ImportFailure.NO_ANSWER, review.trouble)
        assertTrue(review.locked)
    }

    @Test
    fun aNameTheLostAnswerTookIsThePlaylistItself() = runTest {
        open()
        commits += { throw IOException("connection reset") }
        controller.importSongs(config)
        commits += { refusal("playlist_name_taken") }
        val end = controller.importSongs(config)!!
        assertEquals(ImportFailure.ALREADY_THERE, end.failure)
        assertEquals(null to true, review.blocker to review.locked)
        assertNull("it is not imported again", controller.importSongs(config))
        assertEquals(2, sent.size)
    }

    /** The first request has no answer, the second finds no library, then the library is looked at. */
    private suspend fun lostThenAway() {
        commits += { throw IOException("connection reset") }
        controller.importSongs(config)
        commits += { refusal("navidrome_unreachable") }
        controller.importSongs(config)
        assertEquals(ImportBlocker.LIBRARY_UNCHECKED, review.blocker)
        resolved += preview()
        controller.checkReviewAgain(config)
        assertNull(review.blocker)
    }

    @Test
    fun aLostAnswerIsRememberedUntilItsNameHasOne() = runTest {
        open()
        lostThenAway()
        commits += { refusal("playlist_name_taken") }
        assertEquals(ImportFailure.ALREADY_THERE, controller.importSongs(config)!!.failure)
        assertEquals("the same request", 1, sent.map { it.getString("request_id") }.toSet().size)
    }

    @Test
    fun otherSongsAfterALostAnswerAreAnotherRequest() = runTest {
        open()
        lostThenAway()
        controller.updateReview { it.toggle(3) }
        commits += { refusal("playlist_name_taken") }
        assertEquals(ImportFailure.ALREADY_THERE, controller.importSongs(config)!!.failure)
        assertEquals(3, sent.last().getJSONArray("tracks").length())
        assertNotEquals(sent[0].getString("request_id"), sent.last().getString("request_id"))
    }

    @Test
    fun anotherNameAfterALostAnswerHasNoneOfItsOwn() = runTest {
        open()
        lostThenAway()
        controller.updateReview { it.rename("Night Walk 2") }
        commits += { refusal("playlist_name_taken") }
        assertEquals(ImportFailure.NAME_TAKEN, controller.importSongs(config)!!.failure)
        assertEquals(ImportBlocker.NAME_TAKEN, review.blocker)
    }

    @Test
    fun aPlaylistTheListenerHadBeforeIsNotSaidToBeThereNow() = runTest {
        open()
        val playlists = mutableListOf("Night Walk")
        commits += { throw IOException("connection reset") }
        controller.importSongs(config) { it in playlists }
        commits += { refusal("playlist_name_taken") }
        assertEquals(ImportFailure.NAME_TAKEN, controller.importSongs(config) { it in playlists }!!.failure)

        controller.updateReview { it.rename("Night Walk 2") }
        commits += { throw IOException("connection reset") }
        controller.importSongs(config) { it in playlists }
        playlists += "Night Walk 2"
        commits += { refusal("playlist_name_taken") }
        assertEquals(
            "it came with the lost request",
            ImportFailure.ALREADY_THERE,
            controller.importSongs(config) { it in playlists }!!.failure,
        )
    }

    @Test
    fun aFailureGoesWithItsCause() = runTest {
        open()
        commits += { refusal("folder_required") }
        controller.importSongs(config)
        assertEquals(ImportBlocker.FOLDER, review.blocker)
        controller.checkReviewAgain(config)
        assertNull(review.blocker)
        assertNull(review.trouble)

        commits += { refusal("internal") }
        controller.importSongs(config)
        assertEquals(ImportFailure.OTHER, review.trouble)
        controller.updateReview { it.toggle(1) }
        assertNull(review.trouble)
    }

    @Test
    fun aReviewOpenedAgainOfflineSaysSoAndSendsNothing() = runTest {
        open()
        controller.putAside()
        controller.openImport(offlineOnly = true)
        assertEquals(ImportBlocker.OFFLINE, review.blocker)
        assertNull(controller.importSongs(config.copy(offlineOnly = true)))
        controller.putAside()
        controller.openImport()
        assertNull(review.blocker)
        assertTrue(sent.isEmpty())
    }
}
