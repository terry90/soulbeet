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
import org.soulbeet.app.data.TransferImportController
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.data.withTransfers
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
class TransferImportControllerTest {
    private val kept = "Hollow Pines/Night Garden/01.flac"
    private val other = "Low Water.flac"
    private val choices = FfiMatchChoices(FfiMatchKind.ALBUM, emptyList(), missingTags = false)

    private val reasons = mapOf(
        R.string.downloads_refused_moved_on to "moved on",
        R.string.downloads_refused_files_gone to "files gone",
        R.string.downloads_refused_match to "no fit",
        R.string.downloads_refused_link to "wrong link",
        R.string.downloads_refused_input to "check it",
        R.string.downloads_refused_source_gone to "source gone",
        R.string.errors_server_unreachable to "offline",
        R.string.errors_session_expired to "signed out",
        R.string.errors_try_again to "again",
    )

    private val songs = listOf(kept, other).map { song(it.removeSuffix(".flac")) }.toTypedArray()
    private val connected = listed(*songs, kept = setOf(kept, other))

    private inner class Harness(scope: TestScope) {
        val asked = mutableListOf<String>()
        val refused = mutableListOf<String>()
        val finds = ArrayDeque<suspend () -> FfiMatchChoices>()
        val imports = ArrayDeque<suspend () -> Unit>()
        var session = 0L
        val state = MutableStateFlow(AppUiState(showTransfersSheet = true, transferSnapshot = connected))
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun fetchImportChoices(item: String): FfiMatchChoices {
                asked += "find $item"
                return finds.removeFirst()()
            }

            override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice) {
                asked += "import $item"
                imports.removeFirst()()
            }
        }
        val controller = TransferImportController(
            scope = scope,
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            coreProvider = { core },
            session = { session },
            text = { reasons.getValue(it) },
            onRefused = { refused += it },
            ioDispatcher = StandardTestDispatcher(scope.testScheduler),
        )
        val picker get() = state.value.matchPickerState
        val refusals get() = state.value.transferRefusals
    }

    @Test
    fun matchesAreLookedUpOnceAndStayOpenWhileOneIsImported() = runTest {
        val h = Harness(this)
        h.finds += suspend { choices }
        h.imports += suspend { }
        h.controller.findMatches(kept)
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertEquals(MatchPickerUiState(kept, choices = choices), h.picker)

        h.controller.import(kept, FfiImportChoice.AsIs)
        h.controller.import(kept, FfiImportChoice.AsIs)
        assertEquals(MatchPickerUiState(kept, choices = choices), h.picker)
        advanceUntilIdle()
        assertEquals(listOf("find $kept", "import $kept"), h.asked)
        assertNull(h.picker)
    }

    @Test
    fun aRefusalIsReadOnTheCardInPlainWords() = runTest {
        for ((error, reason) in listOf(
            FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = false) to "moved on",
            FfiException.TransferRefused(FfiTransferRefusal.FILES_GONE, gone = false) to "files gone",
            FfiException.TransferRefused(FfiTransferRefusal.MATCH_UNUSABLE, gone = false) to "no fit",
            FfiException.TransferRefused(FfiTransferRefusal.LINK_UNUSABLE, gone = false) to "wrong link",
            FfiException.TransferRefused(FfiTransferRefusal.INPUT_UNUSABLE, gone = false) to "check it",
            FfiException.TransferRefused(FfiTransferRefusal.SOURCE_GONE, gone = false) to "source gone",
            FfiException.TransferRefused(FfiTransferRefusal.OTHER, gone = false) to "again",
            FfiException.ServerHttp(401u, "Unauthorized") to "signed out",
            FfiException.ServerHttp(403u, "<html>Forbidden</html>") to "again",
            FfiException.ServerHttp(500u, "panic at main.rs") to "again",
            FfiException.Http("connection reset") to "offline",
        )) {
            val h = Harness(this)
            h.finds += suspend { throw error }
            h.controller.findMatches(kept)
            advanceUntilIdle()
            assertNull(h.picker)
            assertEquals(mapOf(kept to TransferRefusal(TransferRequest.FIND_MATCHES, reason)), h.refusals)

            h.finds += suspend { choices }
            h.controller.findMatches(kept)
            assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
            advanceUntilIdle()
            h.imports += suspend { throw error }
            h.controller.import(kept, FfiImportChoice.AsIs)
            advanceUntilIdle()
            // The matches stay for another choice.
            assertEquals(MatchPickerUiState(kept, choices = choices), h.picker)
            assertEquals(mapOf(kept to TransferRefusal(TransferRequest.IMPORT, reason)), h.refusals)
            assertEquals(emptyList<String>(), h.refused)
        }
    }

    @Test
    fun twoCardsAreImportedAtOnceAndEachKeepsItsOwnReason() = runTest {
        val h = Harness(this)
        val late = CompletableDeferred<Unit>()
        h.imports += suspend { late.await() }
        h.imports += suspend { throw FfiException.TransferRefused(FfiTransferRefusal.MATCH_UNUSABLE, gone = false) }
        h.finds += suspend { choices }
        h.controller.import(kept, FfiImportChoice.Auto)
        advanceUntilIdle()
        h.controller.findMatches(other)
        advanceUntilIdle()
        h.controller.import(other, FfiImportChoice.AsIs)
        advanceUntilIdle()
        // The first one is still on its way.
        h.controller.import(kept, FfiImportChoice.Auto)
        assertEquals(listOf("import $kept", "find $other", "import $other"), h.asked)
        late.completeExceptionally(FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = false))
        advanceUntilIdle()
        assertEquals(
            mapOf(
                other to TransferRefusal(TransferRequest.IMPORT, "no fit"),
                kept to TransferRefusal(TransferRequest.IMPORT, "moved on"),
            ),
            h.refusals,
        )
        assertEquals(emptyList<String>(), h.refused)
        assertEquals(MatchPickerUiState(other, choices = choices), h.picker)
    }

    @Test
    fun matchesThatAreFoundNoMoreSayNothingOnceAnImportIsOnItsWay() = runTest {
        val h = Harness(this)
        val found = CompletableDeferred<FfiMatchChoices>()
        val taken = CompletableDeferred<Unit>()
        h.finds += suspend { found.await() }
        h.imports += suspend { taken.await() }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        h.controller.import(kept, FfiImportChoice.Auto)
        assertNull(h.picker)
        found.completeExceptionally(FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = true))
        advanceUntilIdle()
        taken.complete(Unit)
        advanceUntilIdle()
        assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
        assertEquals(emptyList<String>(), h.refused)
    }

    @Test
    fun aRefusedImportIsANoticeWhileNoCardCanSayIt() = runTest {
        for (hide in listOf<(AppUiState) -> AppUiState>(
            { it.copy(showTransfersSheet = false) },
            { it.copy(transferSnapshot = connected.copy(connected = false)) },
        )) {
            val h = Harness(this)
            h.imports += suspend {
                h.state.update(hide)
                throw FfiException.TransferRefused(FfiTransferRefusal.OTHER, gone = false)
            }
            h.controller.import(kept, FfiImportChoice.AsIs)
            advanceUntilIdle()
            assertEquals(listOf("again"), h.refused)
        }
    }

    @Test
    fun aRefusalOfWhatNoCardOffersAnyMoreIsANoticeAndStaysWithNoDownload() = runTest {
        for (asks in listOf("matches", "an import")) {
            val h = Harness(this)
            val refuse = suspend {
                // Another device took care of it.
                h.state.update { it.withTransfers(listed(*songs, kept = setOf(other))) }
                throw FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = false)
            }
            if (asks == "matches") {
                h.finds += refuse
                h.controller.findMatches(kept)
            } else {
                h.imports += refuse
                h.controller.import(kept, FfiImportChoice.AsIs)
            }
            advanceUntilIdle()
            assertEquals(listOf("moved on"), h.refused)
            assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
            // The same file is kept again.
            h.state.update { it.withTransfers(connected) }
            assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
        }
    }

    @Test
    fun anAnswerAfterSigningOutDoesNothing() = runTest {
        for (refused in listOf(false, true)) {
            val h = Harness(this)
            val signedOut = AppUiState()
            suspend fun signOut() {
                h.session += 1
                h.state.value = signedOut
                if (refused) throw FfiException.ServerHttp(401u, "Unauthorized")
            }
            h.finds += suspend { signOut(); choices }
            h.controller.findMatches(kept)
            advanceUntilIdle()
            assertEquals(signedOut, h.state.value)

            h.state.value = AppUiState(showTransfersSheet = true, transferSnapshot = connected)
            h.imports += suspend { signOut() }
            h.controller.import(kept, FfiImportChoice.AsIs)
            advanceUntilIdle()
            assertEquals(signedOut, h.state.value)
            assertEquals(emptyList<String>(), h.refused)
        }
    }

    @Test
    fun aDownloadThatIsNotKeptAnyMoreLeavesTheOpenPickerOfAnotherCardAlone() = runTest {
        val h = Harness(this)
        val late = CompletableDeferred<Unit>()
        h.finds += suspend { late.await(); choices }
        h.finds += suspend { choices }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        h.controller.findMatches(other)
        late.completeExceptionally(FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = true))
        advanceUntilIdle()
        assertEquals(listOf("moved on"), h.refused)
        assertEquals(MatchPickerUiState(other, choices = choices), h.picker)
    }
}
