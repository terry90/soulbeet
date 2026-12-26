package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CountDownLatch
import kotlin.concurrent.thread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ReviewStage
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class PlaylistImportViewModelTest {
    private val dispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    private val link = "https://open.spotify.com/playlist/night-walk"
    private val server = ServerSocket(0)

    /** Holds the answer to an import. */
    private val gate = CountDownLatch(1)
    private var refused = 0

    @Before
    fun setUp() {
        SoulbeetCoreProvider.clear()
        thread(isDaemon = true) {
            while (!server.isClosed) runCatching { server.accept() }.onSuccess { thread(isDaemon = true) { it.use(::answer) } }
        }
    }

    @After
    fun tearDown() {
        gate.countDown()
        server.close()
        SoulbeetCoreProvider.clear()
    }

    private fun answer(call: Socket) {
        val input = call.getInputStream().buffered()
        val head = generateSequence { readLine(input) }.takeWhile { it.isNotEmpty() }.toList()
        val length = head.firstOrNull { it.startsWith("Content-Length", ignoreCase = true) }?.substringAfter(":")?.trim()?.toInt() ?: 0
        repeat(length) { input.read() }
        val body = when {
            "/api/share/resolve" in head[0] ->
                """{"kind":"collection","preview":{"platform":"spotify","source_url":"$link","title":"Night Walk",
                    "tracks":[{"index":0,"artist":"Mira Vale","title":"Wisteria"}]}}"""
            "/api/playlists/import/commit" in head[0] -> {
                gate.await()
                val status = if (refused == 0) "queued" else "refused"
                """{"batch_id":"batch-1","playlist_id":"pl-1","playlist_name":"Night Walk","already_in_library":0,
                    "queued_for_download":${1 - refused},"already_running":0,"refused":$refused,
                    "outcomes":[{"position":0,"status":"$status","reason":"download_limit","can_retry":true}]}"""
            }
            // Without a folder nothing can be imported.
            "/api/folder " in head[0] -> "{}"
            else -> "null"
        }.encodeToByteArray()
        val answer = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n"
        call.getOutputStream().apply { write(answer.encodeToByteArray() + body) }.flush()
    }

    private fun readLine(input: java.io.InputStream): String? {
        val line = StringBuilder()
        while (true) {
            when (val byte = input.read()) {
                -1 -> return line.toString().takeIf { it.isNotEmpty() }
                '\n'.code -> return line.toString().trimEnd('\r')
                else -> line.append(byte.toChar())
            }
        }
    }

    /** The answers come on real threads. */
    private suspend fun until(what: String, vm: MainViewModel, isThere: (ShareCaptureUiState) -> Boolean) {
        val end = System.nanoTime() + 20_000_000_000
        while (!isThere(vm.shareCaptureState.value)) {
            if (System.nanoTime() > end) throw AssertionError("no sign of $what: ${vm.shareCaptureState.value}")
            withContext(Dispatchers.IO) { Thread.sleep(5) }
        }
    }

    /** Signs in and imports the one song of the link, then does [meanwhile] before the answer comes. */
    private fun import(meanwhile: (MainViewModel) -> Unit, check: suspend (MainViewModel, syncs: () -> Int) -> Unit) = runTest(dispatcher) {
        val vm = models.own(MainViewModel(ApplicationProvider.getApplicationContext()))
        var syncs = 0
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
            override suspend fun syncNow(forceFull: Boolean): FfiSyncReport {
                syncs++
                return FfiSyncReport(false, 0uL, 0uL, 0uL, 0uL, 0uL, 0uL, emptyList())
            }
        }
        vm.ioDispatcher = dispatcher
        models.started(vm)
        vm.coreClientProvider = { core }
        vm.updateUiStateForTest {
            it.copy(
                config = PersistedAppConfig(
                    serverUrl = "http://127.0.0.1:${server.localPort}",
                    authKind = StoredAuthKind.BEARER,
                    authToken = "bearer-tok",
                    username = "alice",
                ),
            )
        }
        vm.openPlaylistImport()
        vm.playlistImport.changeLink(link)
        vm.playlistImport.readLink()
        until("the review", vm) { it.review != null }
        syncs = 0
        vm.playlistImport.import()
        until("the import", vm) { it.review?.stage == ReviewStage.IMPORTING }
        meanwhile(vm)
        assertEquals("nothing is told before the answer", null to 0, vm.uiState.value.notice to syncs)
        gate.countDown()
        check(vm) { syncs }
    }

    @Test
    fun anImportInItsSheetIsTakenIntoTheLibraryWithoutANotice() = import(meanwhile = {}) { vm, syncs ->
        until("the result", vm) { it.review?.stage == ReviewStage.RESULT }
        until("the sync", vm) { syncs() > 0 }
        assertNull(vm.uiState.value.notice)
    }

    @Test
    fun anImportThatEndsDuringASyncIsTakenInByTheNextOne() = import(
        meanwhile = { vm -> vm.updateUiStateForTest { it.copy(isSyncing = true) } },
    ) { vm, syncs ->
        until("the result", vm) { it.review?.stage == ReviewStage.RESULT }
        dispatcher.scheduler.runCurrent()
        assertEquals(0, syncs())
        vm.updateUiStateForTest { it.copy(isSyncing = false) }
        until("the sync", vm) { syncs() > 0 }
    }

    @Test
    fun anImportWhoseSheetWasClosedSaysHowItEnded() = import(meanwhile = { it.dismissShareCapture() }) { vm, syncs ->
        val notice = vm.uiState.first { it.notice != null }.notice!!
        assertTrue(notice.message, "Night Walk" in notice.message)
        assertNull(notice.action)
        until("the sync", vm) { syncs() > 0 }
    }

    @Test
    fun aRefusedSongIsOpenedFromTheNotice() {
        refused = 1
        import(meanwhile = { it.dismissShareCapture() }) { vm, _ ->
            val notice = vm.uiState.first { it.notice != null }.notice!!
            assertEquals("Review song", notice.action!!.label)
            notice.action!!.run()
            assertEquals(ReviewStage.RESULT, vm.shareCaptureState.value.review?.stage)
            assertEquals("Wisteria", vm.shareCaptureState.value.review?.result?.refusedSongs?.single()?.track?.title)
        }
    }

    @Test
    fun aRefusedSongThatIsOpenOrGivenUpIsNotToldOnceMore() {
        refused = 1
        import(meanwhile = { it.dismissShareCapture() }) { vm, _ ->
            vm.uiState.first { it.notice != null }
            vm.openPlaylistImport()
            vm.playlistImport.openKept()
            assertNull(vm.uiState.value.notice)
        }
    }

    @Test
    fun aDismissedImportTakesItsNoticeAlong() {
        refused = 1
        import(meanwhile = { it.dismissShareCapture() }) { vm, _ ->
            vm.uiState.first { it.notice != null }
            vm.openPlaylistImport()
            vm.playlistImport.dropKept()
            assertNull(vm.uiState.value.notice)
        }
    }
}
