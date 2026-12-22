package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.soulbeet.app.data.LibraryImportController
import org.soulbeet.app.data.withLibraryImports
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportRefusal
import org.soulbeet.core.FfiImportStatus
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
class LibraryImportControllerTest {
    private val song = failedSong("Low Water")
    private val card = importCard(open = openSongs(FfiOpenKind.FAILED, song, failed = 2))

    private val reasons = mapOf(
        R.string.errors_server_unreachable to "offline",
        R.string.activity_another_running to "another one runs",
        R.string.downloads_refused_files_gone to "files gone",
    )

    private inner class Harness(scope: TestScope) {
        val asked = mutableListOf<String>()
        val told = mutableListOf<String>()
        val answers = ArrayDeque<suspend () -> FfiImportRefusal?>()
        val state = MutableStateFlow(AppUiState(showTransfersSheet = true).withLibraryImports(libraryImports(card), 0))
        private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun controlLibraryImport(importId: String, control: FfiImportControl): FfiImportRefusal? {
                asked += "$control $importId"
                return answers.removeFirst()()
            }

            override suspend fun importLibrarySong(
                importId: String,
                songId: String,
                choice: FfiImportChoice,
            ): FfiImportRefusal? {
                asked += "import $songId of $importId"
                return answers.removeFirst()()
            }

            override suspend fun removeLibrarySong(importId: String, songId: String): FfiImportRefusal? {
                asked += "remove $songId of $importId"
                return answers.removeFirst()()
            }
        }
        val controller = LibraryImportController(
            scope = scope,
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            coreProvider = { core },
            text = { reasons.getValue(it) },
            onRefused = { told += it },
            ioDispatcher = StandardTestDispatcher(scope.testScheduler),
        )
    }

    @Test
    fun whyTheServerRefusedStaysWithWhatWasAskedUntilItIsAskedAgain() = runTest {
        val h = Harness(this)
        h.answers += suspend { FfiImportRefusal.NoAnswer }
        h.answers += suspend { FfiImportRefusal.Said(FfiTransferRefusal.FILES_GONE) }
        h.controller.control(card, FfiImportControl.PAUSE)
        h.controller.import(card, song, FfiImportChoice.Auto)
        advanceUntilIdle()
        assertEquals(listOf("PAUSE import-Incoming", "import Low Water of import-Incoming"), h.asked)
        assertEquals("offline", h.state.value.libraryImports.refusal(card))
        assertEquals("files gone", h.state.value.libraryImports.refusal(song))

        val answer = CompletableDeferred<FfiImportRefusal?>()
        h.answers += suspend { answer.await() }
        h.controller.remove(card, song)
        assertNull(h.state.value.libraryImports.refusal(song))
        answer.complete(null)
        advanceUntilIdle()
        assertNull(h.state.value.libraryImports.refusal(song))
        assertEquals("offline", h.state.value.libraryImports.refusal(card))
    }

    @Test
    fun aRefusalGoesWithTheStateItWasAbout() = runTest {
        val h = Harness(this)
        h.answers += suspend { FfiImportRefusal.AnotherRunning }
        h.controller.control(card, FfiImportControl.PAUSE)
        advanceUntilIdle()
        assertEquals("another one runs", h.state.value.libraryImports.refusal(card))
        assertNull(h.state.value.libraryImports.refusal(importCard(FfiImportStatus.PAUSED)))

        h.state.update { it.withLibraryImports(libraryImports(importCard(from = "Vinyl")), 1) }
        assertEquals(emptyMap<String, Any>(), h.state.value.libraryImports.refusals)
    }

    @Test
    fun aListenerWhoLeftTheSheetIsStillToldWhy() = runTest {
        val h = Harness(this)
        h.answers += suspend { throw IllegalStateException("the core is closed") }
        h.controller.import(card, song, FfiImportChoice.Auto)
        h.state.update { it.copy(showTransfersSheet = false) }
        advanceUntilIdle()
        assertEquals(listOf("offline"), h.told)
        assertNull(h.state.value.libraryImports.refusal(song))
    }

    @Test
    fun songsThatNeedTheirListenerAreCountedWithTheDownloadsThatDo() {
        val downloads = FfiTransferSnapshot(
            connected = true, items = emptyList(), groups = emptyList(), history = emptyList(),
            activeCount = 0u, needsAttentionCount = 3u,
        )
        val state = AppUiState(transferSnapshot = downloads).withLibraryImports(libraryImports(card), 0)
        assertEquals(5, state.needsAttentionTransfersCount)
        val solved = state.withLibraryImports(libraryImports(card, openSongs = 1), 0)
        assertEquals(4, solved.needsAttentionTransfersCount)
        assertEquals(3, solved.withLibraryImports(null, 0).needsAttentionTransfersCount)
        val offline = solved.copy(config = solved.config.copy(offlineOnly = true))
        assertEquals(3, offline.withLibraryImports(libraryImports(card), 0).needsAttentionTransfersCount)
    }

    @Test
    fun aFinishedImportStaysOnlyWhileASongOfItNeedsItsListener() {
        val done = importCard(FfiImportStatus.COMPLETED, from = "Vinyl")
        val failed = importCard(FfiImportStatus.FAILED, from = "Tapes")
        val open = importCard(FfiImportStatus.COMPLETED, card.open)
        val paused = importCard(FfiImportStatus.PAUSED, from = "Rips")
        val state = AppUiState().withLibraryImports(libraryImports(done, open, failed, paused), 0)
        assertEquals(listOf("Incoming", "Rips"), state.libraryImports.cards.map { it.from })
    }
}
