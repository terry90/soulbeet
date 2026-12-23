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
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.ImportWay
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
import org.soulbeet.app.data.TransferImportController
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.data.key
import org.soulbeet.app.data.withTransfers
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
class TransferImportControllerTest {
    private val kept = "Hollow Pines/Night Garden/01.flac"
    private val other = "Low Water.flac"
    private val choices = matches(edition("r1"), edition("r2"))
    private val first = FfiImportChoice.Candidate("MusicBrainz", "r1")

    private val reasons = mapOf(
        R.string.downloads_refused_moved_on to "moved on",
        R.string.downloads_refused_files_gone to "files gone",
        R.string.downloads_refused_changed to "changed",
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
        private val testScheduler = scope.testScheduler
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

            override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) {
                asked += listOfNotNull("import $item", job).joinToString(" of ")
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
        val picker get() = state.value.matchPickers[kept]
        val draft get() = picker?.draft

        /** The matches of [item] are found and the first one is chosen. */
        fun choose(item: String = kept, found: FfiMatchChoices = choices) {
            finds += suspend { found }
            controller.findMatches(item)
            testScheduler.advanceUntilIdle()
            controller.edit(item) { it.copy(picked = found.candidates.first().key) }
        }
        val refusals get() = state.value.transferRefusals
    }

    @Test
    fun matchesAreLookedUpOnceAndStayWhileOneIsImportedOnce() = runTest {
        val h = Harness(this)
        h.finds += suspend { choices }
        h.imports += suspend { }
        h.controller.findMatches(kept)
        h.controller.findMatches(kept)
        assertEquals(MatchPickerUiState(isFinding = true), h.picker)
        advanceUntilIdle()
        assertEquals(MatchPickerUiState(MatchDraft.of(choices), isOpen = true), h.picker)

        h.controller.edit(kept) { it.copy(picked = choices.candidates[0].key) }
        h.controller.import(kept, first)
        h.controller.import(kept, first)
        // What is on its way cannot be changed any more.
        h.controller.edit(kept) { it.copy(picked = choices.candidates[1].key) }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertEquals(listOf("find $kept", "import $kept"), h.asked)
        // The card itself says how it goes on, with the matches as they were.
        assertEquals(choices.candidates[0].key, h.draft?.picked)
        assertTrue(h.picker!!.isOpen)
        assertTrue(h.draft!!.isSent)
    }

    @Test
    fun matchingAgainKeepsTheOneThatWasPicked() = runTest {
        val h = Harness(this)
        h.choose()
        h.imports += suspend { }
        h.controller.import(kept, FfiImportChoice.Auto)
        advanceUntilIdle()
        h.finds += suspend { choices }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertEquals(choices.candidates.first().key, h.draft?.picked)
        assertEquals(emptyList<suspend () -> FfiMatchChoices>(), h.finds)
    }

    @Test
    fun aChoiceNamesTheImportItsMatchesAreFor() = runTest {
        val h = Harness(this)
        h.choose(found = matches(edition("r1"), job = "night-garden"))
        h.imports += suspend { throw FfiException.TransferRefused(FfiTransferRefusal.MATCH_UNUSABLE, gone = false) }
        h.controller.import(kept, first)
        advanceUntilIdle()
        // Trying again is about whatever is kept now.
        h.imports += suspend { }
        h.controller.import(kept, FfiImportChoice.Auto)
        advanceUntilIdle()
        assertEquals(listOf("find $kept", "import $kept of night-garden", "import $kept"), h.asked)
    }

    @Test
    fun aChoiceForAnotherImportIsDroppedAndTheMatchesOfWhatIsKeptOpen() = runTest {
        val song = matches(recording("s1", "Night Garden", 2021, "US"), kind = FfiMatchKind.TRACK, job = "cold-frame")
        val h = Harness(this)
        h.choose(found = matches(edition("r1"), job = "night-garden"))
        h.imports += suspend { throw FfiException.TransferRefused(FfiTransferRefusal.CHANGED, gone = false) }
        h.finds += suspend { song }
        h.controller.import(kept, first)
        advanceUntilIdle()
        assertEquals(listOf("find $kept", "import $kept of night-garden", "find $kept"), h.asked)
        assertEquals(MatchPickerUiState(MatchDraft.of(song), isOpen = true), h.picker)
        assertEquals(mapOf(kept to TransferRefusal(TransferRequest.IMPORT, "changed")), h.refusals)
        assertEquals(emptyList<String>(), h.refused)

        // What is chosen now is about the import that is kept.
        h.imports += suspend { }
        h.controller.import(kept, FfiImportChoice.Candidate("MusicBrainz", "s1"))
        advanceUntilIdle()
        assertEquals("import $kept of cold-frame", h.asked.last())
    }

    @Test
    fun aChoiceForAnotherImportOpensNothingOnceTheListIsLeft() = runTest {
        val h = Harness(this)
        h.choose()
        h.imports += suspend { throw FfiException.TransferRefused(FfiTransferRefusal.CHANGED, gone = false) }
        h.controller.import(kept, first)
        h.state.update { it.copy(showTransfersSheet = false) }
        advanceUntilIdle()
        assertEquals(null, h.picker)
        assertEquals(listOf("changed"), h.refused)
        assertEquals("import $kept", h.asked.last())
    }

    @Test
    fun aSongOfAnAlbumThatWasSplitStartsWithoutTheChoicesForTheAlbum() = runTest {
        val song = matches(recording("s1", "Night Garden", 2021, "US"), kind = FfiMatchKind.TRACK)
        for (isTold in listOf(true, false)) {
            val h = Harness(this)
            h.choose()
            if (isTold) {
                h.imports += suspend { }
                h.controller.import(kept, FfiImportChoice.AsSingletons)
                advanceUntilIdle()
            }
            h.finds += suspend { song }
            h.controller.findMatches(kept)
            advanceUntilIdle()
            assertEquals(MatchPickerUiState(MatchDraft.of(song), isOpen = true), h.picker)
            // Nobody chose anything for it, so nothing is taken back.
            assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
        }
    }

    @Test
    fun aRefusalIsReadOnTheCardInPlainWordsAndTakesNothingAway() = runTest {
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

            h.choose()
            assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
            h.controller.edit(kept) { it.copy(link = "https://musicbrainz.org/release/x", waysOpen = true) }
            val chosen = h.draft!!
            h.imports += suspend { throw error }
            h.controller.import(kept, first)
            advanceUntilIdle()
            // Everything stays for another try, and the reason belongs to the button that asked.
            assertEquals(chosen.copy(asked = ImportWay.MATCH), h.draft)
            assertTrue(h.picker!!.isOpen)
            assertEquals(mapOf(kept to TransferRefusal(TransferRequest.IMPORT, reason)), h.refusals)
            assertEquals(emptyList<String>(), h.refused)
        }
    }

    @Test
    fun aReasonIsGoneOnceSomethingElseIsChosen() = runTest {
        val h = Harness(this)
        h.choose()
        h.imports += suspend { throw FfiException.TransferRefused(FfiTransferRefusal.MATCH_UNUSABLE, gone = false) }
        h.controller.import(kept, first)
        advanceUntilIdle()
        h.controller.edit(kept) { it.copy(waysOpen = true) }
        assertEquals(1, h.refusals.size)
        h.controller.edit(kept) { it.copy(picked = choices.candidates[1].key) }
        assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
    }

    @Test
    fun hidingTheMatchesKeepsWhatWasChosenAndStopsAskingForThem() = runTest {
        val h = Harness(this)
        h.choose()
        val again = CompletableDeferred<FfiMatchChoices>()
        h.finds += suspend { again.await() }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertTrue(h.picker!!.isOpen && h.picker!!.isFinding)
        h.controller.close(kept)
        again.complete(choices)
        advanceUntilIdle()
        assertEquals(false, h.picker!!.isOpen || h.picker!!.isFinding)
        assertEquals(choices.candidates[0].key, h.draft?.picked)

        // Shown again, they are looked up again and the choice is still there.
        h.finds += suspend { matches(edition("r3"), edition("r1")) }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertTrue(h.picker!!.isOpen)
        assertEquals(choices.candidates[0].key, h.draft?.picked)
    }

    @Test
    fun matchesThatDoNotLoadAgainStayAndSayWhy() = runTest {
        val h = Harness(this)
        h.choose()
        h.finds += suspend { throw FfiException.Http("connection reset") }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertEquals("offline", h.picker?.reloadRefusal)
        assertEquals(choices.candidates[0].key, h.draft?.picked)
        assertEquals(emptyMap<String, TransferRefusal>(), h.refusals)
    }

    @Test
    fun aChoiceThatIsNoLongerFoundIsTakenBackAndSaid() = runTest {
        val h = Harness(this)
        h.choose()
        h.finds += suspend { matches(edition("r2")) }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertNull(h.draft?.picked)
        assertEquals(mapOf(kept to TransferRefusal(TransferRequest.IMPORT, "no fit")), h.refusals)
        assertEquals(ImportWay.MATCH, h.draft?.asked)
    }

    @Test
    fun aChoiceThatIsGoneWithEveryMatchIsSaidToo() = runTest {
        val h = Harness(this)
        h.choose()
        h.finds += suspend { matches() }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        assertTrue(h.draft!!.hasLostWay)
        assertEquals(mapOf(kept to TransferRefusal(TransferRequest.IMPORT, "no fit")), h.refusals)
    }

    @Test
    fun matchesInFrontOfTheListenerLoadAgainInAnotherLanguage() = runTest {
        val h = Harness(this)
        fun inWords(words: String) = matches(edition("r1", difference = words))
        val old = CompletableDeferred<FfiMatchChoices>()
        h.choose(other)
        h.controller.close(other)
        h.choose(found = inWords("Year differs"))
        h.finds += suspend { old.await() }
        h.controller.findMatches(kept)
        advanceUntilIdle()
        h.asked.clear()
        // What is still on its way was asked for in the old language.
        h.finds += suspend { inWords("Das Jahr weicht ab") }
        h.controller.languageChanged()
        old.complete(inWords("Year differs"))
        advanceUntilIdle()
        assertEquals(listOf("find $kept"), h.asked)
        assertEquals("Das Jahr weicht ab", h.draft?.found?.candidates?.single()?.difference)
        assertEquals(edition("r1").key, h.draft?.picked)
        assertTrue(h.picker!!.isOpen)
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
        assertEquals(true, h.state.value.matchPickers[other]?.isOpen)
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
        assertEquals(MatchPickerUiState(), h.picker)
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
            { it.copy(transferSnapshot = connected.copy(connected = false, freshness = FfiFreshness.STALE)) },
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
        assertNull(h.picker)
        assertEquals(true, h.state.value.matchPickers[other]?.isOpen)
    }
}
