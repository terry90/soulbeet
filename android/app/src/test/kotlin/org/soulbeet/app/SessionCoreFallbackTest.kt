package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import java.util.Base64
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.job
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.LibraryImportController
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiEndlessResponse
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessState
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SessionSignInRequired

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class SessionCoreFallbackTest {
    private val store = AppPreferencesStore(
        ApplicationProvider.getApplicationContext<Application>(),
        encryptSecret = { it },
        decryptSecret = { it },
    )
    private val api = SoulbeetApiClient(OkHttpClient.Builder().addInterceptor { chain ->
        Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1)
            .code(401).message("Unauthorized").body("".toResponseBody()).build()
    }.build())
    private val sent = mutableListOf<String>()
    private var offline = false
    private val delegate = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override fun isOfflineOnly() = offline
        override fun showLibraryImports(isShown: Boolean) { sent += if (isShown) "open" else "close" }
        override fun refreshLibraryImports() { sent += "refresh" }
        override fun showImportKind(importId: String, kind: FfiOpenKind) { sent += "kind" }
        override fun turnImportSong(importId: String, forward: Boolean) { sent += "turn" }
        override fun readImportSongsAgain(importId: String) { sent += "again" }
        override suspend fun coverArtLocalPath(coverArtId: String) = "cached"
        override suspend fun getOrFetchCoverArt(coverArtId: String, size: UInt?) = "remote"
        override suspend fun endlessNextWithOffline(req: FfiEndlessRequest, offlineOnly: Boolean): FfiEndlessResponse {
            if (!offlineOnly) sent += "endless"
            return FfiEndlessResponse(emptyList(), FfiEndlessFeel.BALANCED, false)
        }
        override suspend fun search(query: String, limit: UInt): FfiSearchResults {
            sent += "search"
            return searchLocal(query, limit)
        }
        override suspend fun searchLocal(query: String, limit: UInt) = FfiSearchResults(
            query, true, 0uL, emptyList(), emptyList(), emptyList(), emptyList(), emptyList(), emptyList(), null, false,
        )
        override suspend fun syncEndlessSettings(
            previous: FfiEndlessSettings,
            edit: FfiEndlessSettings?,
            replay: Boolean,
            useLocal: Boolean?,
        ): FfiEndlessState {
            if (!offline) sent += "settings"
            return FfiEndlessState(edit ?: previous, FfiEndlessSync.OFFLINE)
        }
    }
    private lateinit var core: SessionCoreClient
    private val sessions = SessionRenewal(store, api, { core }, { false })

    private suspend fun expired() {
        val claims = Base64.getUrlEncoder().withoutPadding().encodeToString("""{"sub":"u","exp":1}""".toByteArray())
        store.saveSession("https://music.example.com", StoredAuthKind.BEARER, "header.$claims.signature", "mara")
        core = SessionCoreClient(delegate, sessions)
    }

    @After
    fun clear() = runTest { store.clearSession() }

    @Test
    fun refusedSessionStillSearchesLocallyAndUsesSavedSongsAndArt() = runTest {
        expired()
        val request = FfiEndlessRequest(emptyList(), emptyList(), emptyList(), null, null, null)
        core.endlessNextWithOffline(request, true)
        assertTrue(sessions.rejected.value == null)
        core.endlessNextWithOffline(request, false)
        assertTrue(sessions.needsSignIn(store.getSnapshot()))
        assertEquals("song", core.search("song", 5u).query)
        assertEquals("cached", core.getOrFetchCoverArt("album", 300u))
        assertTrue(sent.isEmpty())
    }

    @Test
    fun refusedSessionCannotReplayEndlessEditsButOfflineEditsStillWork() = runTest {
        expired()
        val saved = FfiEndlessSettings(true, FfiEndlessFeel.TIGHT, 8u, 3u, false)
        val edit = saved.copy(enabled = false)
        val failed = runCatching { core.syncEndlessSettings(saved, null, true, null) }
        assertTrue(sent.isEmpty())
        assertTrue(failed.exceptionOrNull() is SessionSignInRequired)
        offline = true
        assertEquals(edit, core.syncEndlessSettings(saved, edit, false, null).settings)
        assertTrue(sent.isEmpty())
    }

    private fun CoroutineScope.imports(prepare: suspend (CoreClient) -> Unit) = LibraryImportController(
        scope = this,
        readState = { AppUiState() },
        updateState = {},
        coreProvider = { core },
        text = { "offline" },
        onRefused = {},
        onSolved = {},
        prepare = prepare,
    )

    @Test
    fun refusedSessionCannotStartImportRequests() = runTest {
        expired()
        val controller = imports { sessions.prepareCore(it) }
        val card = importCard()
        controller.show(true)
        controller.refresh()
        controller.showKind(card, FfiOpenKind.FAILED)
        controller.turn(card, forward = true)
        controller.readAgain(card)
        coroutineContext.job.children.toList().joinAll()
        assertTrue(sent.isEmpty())
        assertTrue(sessions.needsSignIn(store.getSnapshot()))
    }

    @Test
    fun closingImportsWhileRenewalIsInFlightCannotReopenThem() = runTest {
        expired()
        val ready = CompletableDeferred<Unit>()
        val controller = imports { ready.await() }
        controller.show(true)
        runCurrent()
        controller.show(false)
        ready.complete(Unit)
        advanceUntilIdle()
        assertEquals(listOf("close"), sent)
        controller.show(true)
        advanceUntilIdle()
        assertEquals(listOf("close", "open"), sent)
    }
}
