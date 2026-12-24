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
import org.soulbeet.app.data.ImportWay
import org.soulbeet.app.data.LibraryImportController
import org.soulbeet.app.data.key
import org.soulbeet.app.data.withLibraryImports
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportRefusal
import org.soulbeet.core.FfiImportSong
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
        R.string.downloads_refused_match to "choose another",
    )

    private inner class Harness(scope: TestScope) {
        val asked = mutableListOf<String>()
        val told = mutableListOf<String>()
        val answers = ArrayDeque<suspend () -> FfiImportRefusal?>()
        val state = MutableStateFlow(AppUiState(showTransfersSheet = true).withLibraryImports(libraryImports(card), 0))
        private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun controlLibraryImport(importId: String, control: FfiImportControl, heldMs: ULong): FfiImportRefusal? {
                asked += "$control $importId"
                return answers.removeFirst()()
            }

            override suspend fun importLibrarySong(
                importId: String,
                songId: String,
                choice: FfiImportChoice,
                heldMs: ULong,
            ): FfiImportRefusal? {
                asked += "import $songId of $importId"
                return answers.removeFirst()()
            }

            override suspend fun removeLibrarySong(importId: String, songId: String, heldMs: ULong): FfiImportRefusal? {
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
            onSolved = { told += "${it.title} ${if (it.isImported) "imported" else "removed"}" },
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
    fun whatWasChosenForASongStaysWhileAnotherOneIsShownAndAfterARefusal() = runTest {
        val h = Harness(this)
        val album = importSong("Night Garden", choices = matches(edition("r1"), edition("r2")))
        val imports = { h.state.value.libraryImports }
        val draft = { imports().drafts.getValue("Night Garden") }
        fun shows(song: FfiImportSong) = h.state.update {
            it.withLibraryImports(libraryImports(importCard(open = openSongs(FfiOpenKind.NEEDS_MATCH, song, 2))), 1)
        }
        shows(album)
        h.controller.findMatches(card, album)
        h.controller.editMatches(album) { it.copy(picked = edition("r2").key) }
        shows(importSong("Low Water"))
        shows(album)
        h.controller.findMatches(card, album)
        assertEquals(edition("r2").key, draft().picked)

        h.answers += suspend { FfiImportRefusal.Said(FfiTransferRefusal.FILES_GONE) }
        h.controller.import(importCard(), album, FfiImportChoice.Candidate("MusicBrainz", "r2"))
        advanceUntilIdle()
        assertEquals(ImportWay.MATCH, draft().asked)
        assertEquals(edition("r2").key, draft().picked)
        assertEquals("files gone", imports().refusal(album))
        // What only opens another way changes nothing that was asked for.
        h.controller.editMatches(album) { it.copy(waysOpen = true) }
        assertEquals("files gone", imports().refusal(album))
        h.controller.editMatches(album) { it.copy(picked = edition("r1").key) }
        assertNull(imports().refusal(album))

        h.answers += suspend { FfiImportRefusal.NoAnswer }
        h.controller.remove(importCard(), album)
        advanceUntilIdle()
        assertNull("it is about the song, not about a way to import it", draft().asked)
        assertEquals("offline", imports().refusal(album))
    }

    @Test
    fun aChosenReleaseThatIsGoneIsNotImported() = runTest {
        val h = Harness(this)
        val before = importSong("Night Garden", choices = matches(edition("r1"), edition("r2")))
        val after = importSong("Night Garden", choices = matches(edition("r1")))
        h.controller.findMatches(card, before)
        h.controller.editMatches(before) { it.copy(picked = edition("r2").key) }
        h.controller.findMatches(card, after)
        val imports = h.state.value.libraryImports
        assertNull(imports.drafts.getValue("Night Garden").picked)
        assertEquals("choose another", imports.refusal(after))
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
    fun aRefusalWaitsForItsListenerToComeBackToTheSong() = runTest {
        val h = Harness(this)
        h.answers += suspend { FfiImportRefusal.NoAnswer }
        h.controller.import(card, song, FfiImportChoice.Auto)
        val other = importCard(open = openSongs(FfiOpenKind.FAILED, failedSong("Greenhouse Radio"), failed = 2, place = 2))
        h.controller.update(libraryImports(other), 1)
        advanceUntilIdle()
        h.controller.update(libraryImports(other), 2)
        h.controller.update(libraryImports(card), 3)
        assertEquals("offline", h.state.value.libraryImports.refusal(song))
        // Nothing of a song is left once it needs nothing more.
        h.controller.findMatches(card, song)
        h.controller.update(libraryImports(card, solved = solvedSong("Low Water")), 4)
        assertNull(h.state.value.libraryImports.refusal(song))
        assertEquals(emptySet<String>(), h.state.value.libraryImports.drafts.keys)
    }

    @Test
    fun theSheetTellsWhatBecameOfTheLastSongWhenNoCardIsLeftToSayIt() = runTest {
        val h = Harness(this)
        val rips = importCard(from = "Rips")
        h.controller.update(libraryImports(card, rips), 1)
        h.controller.update(libraryImports(rips, solved = solvedSong("Low Water", nth = 1)), 2)
        assertEquals("a card is left", emptyList<String>(), h.told)
        h.controller.update(libraryImports(solved = solvedSong("Low Water", nth = 1)), 3)
        assertEquals("the import went on its own", emptyList<String>(), h.told)

        h.controller.update(libraryImports(card, solved = solvedSong("Low Water", nth = 1)), 4)
        h.controller.update(libraryImports(solved = solvedSong("Tape Noise", nth = 2)), 5)
        h.controller.update(libraryImports(solved = solvedSong("Tape Noise", nth = 2)), 6)
        assertEquals(listOf("Tape Noise imported"), h.told)

        h.controller.update(libraryImports(card, solved = solvedSong("Tape Noise", nth = 2)), 7)
        h.state.update { it.copy(showTransfersSheet = false) }
        h.controller.update(libraryImports(solved = solvedSong("Low Water", nth = 3)), 8)
        assertEquals("nobody looks at it", 1, h.told.size)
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
            connected = true, freshness = FfiFreshness.LIVE,
            items = emptyList(), groups = emptyList(), history = emptyList(),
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
    fun whatItsListenerChoseGoesWithTheLastSongThatNeedsThem() = runTest {
        val h = Harness(this)
        h.controller.findMatches(card, song)
        h.controller.update(libraryImports(card), 1)
        assertEquals(setOf("Low Water"), h.state.value.libraryImports.drafts.keys)
        h.controller.update(libraryImports(importCard()), 2)
        assertEquals(emptySet<String>(), h.state.value.libraryImports.drafts.keys)
    }
}
