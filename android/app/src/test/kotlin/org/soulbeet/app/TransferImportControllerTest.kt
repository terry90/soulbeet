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
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
class TransferImportControllerTest {
    private val kept = "Hollow Pines/Night Garden/01.flac"
    private val other = "Low Water.flac"
    private val choices = FfiMatchChoices(FfiMatchKind.ALBUM, emptyList(), missingTags = false)

    private inner class Harness(scope: TestScope) {
        val asked = mutableListOf<String>()
        val refused = mutableListOf<String>()
        val finds = ArrayDeque<suspend () -> FfiMatchChoices>()
        val imports = ArrayDeque<suspend () -> Unit>()
        val state = MutableStateFlow(AppUiState())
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
            text = { if (it == R.string.errors_server_unreachable) "offline" else "again" },
            onRefused = { refused += it },
            ioDispatcher = StandardTestDispatcher(scope.testScheduler),
        )
        val picker get() = state.value.matchPickerState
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
        h.controller.close()
        assertEquals(MatchPickerUiState(kept, choices = choices, submitting = true), h.picker)
        advanceUntilIdle()
        assertEquals(listOf("find $kept", "import $kept"), h.asked)
        assertNull(h.picker)
    }

    @Test
    fun aRefusalIsReadOnTheCardInPlainWords() = runTest {
        for ((error, reason) in listOf(
            FfiException.ServerHttp(409u, "The kept files are gone") to "The kept files are gone",
            FfiException.ServerHttp(500u, "panic at main.rs") to "again",
            FfiException.Http("connection reset") to "offline",
        )) {
            val h = Harness(this)
            h.finds += suspend { throw error }
            h.controller.findMatches(kept)
            advanceUntilIdle()
            assertEquals(MatchPickerUiState(kept, error = reason), h.picker)

            h.imports += suspend { throw error }
            h.controller.import(kept, FfiImportChoice.AsIs)
            advanceUntilIdle()
            assertEquals(MatchPickerUiState(kept, error = reason), h.picker)
        }
    }

    @Test
    fun aCardOutOfSightStillTellsWhyItsImportWasRefused() = runTest {
        val h = Harness(this)
        val late = CompletableDeferred<Unit>()
        h.imports += suspend { late.await() }
        h.finds += suspend { choices }
        h.controller.import(kept, FfiImportChoice.AsIs)
        advanceUntilIdle()
        h.controller.findMatches(other)
        late.completeExceptionally(FfiException.ServerHttp(409u, "Someone else imports it"))
        advanceUntilIdle()
        assertEquals(listOf("Someone else imports it"), h.refused)
        assertEquals(MatchPickerUiState(other, choices = choices), h.picker)
    }
}
