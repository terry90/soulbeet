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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.data.TransferCleanupController
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.data.key
import org.soulbeet.app.data.says
import org.soulbeet.app.data.withRefusal
import org.soulbeet.app.data.withTransfers
import org.soulbeet.app.ui.noTransferDetails
import org.soulbeet.core.FfiCheckOffer
import org.soulbeet.core.FfiDiscardReply
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiLibraryCheck
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.corebindings.CoreClient

internal fun song(id: String) = FfiTransferItem(
    id = id, item = "$id.flac", source = "peer", backend = "slskd", batchId = null, batchLabel = null,
    title = id, artist = "", state = FfiTransferState.DOWNLOADING, progress = 1.0, speedBps = 0.0,
    sizeBytes = 1uL, transferredBytes = 0uL, error = null, skipReason = null, candidateCount = null,
    canCancel = true, needsAttention = false, isActive = true, problem = null, menu = emptyList(), importSent = false,
    isChecking = false, details = null,
)

private fun transferGroup(item: FfiTransferItem, isKept: Boolean, check: FfiLibraryCheck? = null) = FfiTransferGroup(
    groupId = item.id, batchId = null, isAlbum = false, title = item.title, artist = item.artist,
    section = FfiTransferSection.IN_PROGRESS, notes = emptyList(), ending = null, check = check, percent = 0u,
    items = listOf(item), activeCount = 0u, needsAttentionCount = 0u, completedCount = 0u,
    keptItem = item.item.takeIf { isKept }, importSent = false, lossyService = null, main = null, menu = emptyList(),
    opensDetails = true, details = noTransferDetails, removable = emptyList(),
)

/** The list of these downloads, of which [kept] can be imported again. */
internal fun listed(vararg items: FfiTransferItem, kept: Set<String> = emptySet(), freshness: FfiFreshness = FfiFreshness.LIVE) =
    FfiTransferSnapshot(
        connected = freshness == FfiFreshness.LIVE, freshness = freshness, items = items.toList(), history = emptyList(),
        groups = items.map { transferGroup(it, isKept = it.item in kept) },
        activeCount = 0u, needsAttentionCount = 0u,
    )

private fun missing(id: String) =
    song(id).copy(state = FfiTransferState.NEEDS_ATTENTION, canCancel = false, isActive = false)

/** The list of these songs, which the library was asked for or can be. */
private fun lookedFor(vararg items: FfiTransferItem, offer: FfiCheckOffer) = FfiTransferSnapshot(
    connected = true, freshness = FfiFreshness.LIVE, items = items.toList(), history = emptyList(),
    groups = items.map { item ->
        val check = FfiLibraryCheck(missing = 1u, items = listOf(item.item), offer = offer, ended = null)
        transferGroup(item, isKept = false, check = check)
    },
    activeCount = 0u, needsAttentionCount = items.size.toUInt(),
)

@OptIn(ExperimentalCoroutinesApi::class)
class TransferCleanupControllerTest {
    private val kept = "Hollow Pines/Night Garden/01.flac"
    private val files = listOf("01 Cold Frame.flac", "02 Greenhouse Radio.flac")

    private inner class Harness(scope: TestScope) {
        val asked = mutableListOf<String>()
        val replies = ArrayDeque<suspend () -> FfiDiscardReply>()
        val discarded = mutableListOf<Pair<String, Int>>()
        val pickers = mapOf("other.flac" to MatchPickerUiState(MatchDraft.of(matches()), isOpen = true))
        val state = MutableStateFlow(AppUiState(matchPickers = pickers))
        val notices = mutableListOf<String>()
        val stops = ArrayDeque<suspend () -> Unit>()
        var session = 0L
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun stopDownloads(items: List<String>) {
                asked += "stop $items"
                stops.removeFirst()()
            }

            override suspend fun checkLibrary(items: List<String>) {
                asked += "look $items"
                stops.removeFirst()()
            }

            override suspend fun forgetLooks() {
                asked += "forget looks"
            }

            override suspend fun clearTransferHistory(items: List<String>): UInt {
                asked += "clear $items"
                return items.size.toUInt()
            }

            override suspend fun dismissTransfers(items: List<String>): UInt {
                asked += "dismiss $items"
                return items.size.toUInt()
            }

            override suspend fun previewDiscard(item: String): FfiDiscardReply {
                asked += "preview $item"
                return replies.removeFirst()()
            }

            override suspend fun discardDownloads(item: String, scope: String): FfiDiscardReply {
                asked += "discard $item $scope"
                return replies.removeFirst()()
            }
        }
        val controller = TransferCleanupController(
            scope = scope,
            readState = { state.value },
            updateState = { transform -> state.update(transform) },
            coreProvider = { core },
            session = { session },
            onDiscarded = { title, deleted -> discarded += title to deleted },
            text = { if (it == R.string.downloads_refused_moved_on) "moved on" else "again" },
            onRefused = { notices += it },
            ioDispatcher = StandardTestDispatcher(scope.testScheduler),
        )
        val step get() = state.value.discardReview?.step

        fun reply(vararg next: FfiDiscardReply) = next.forEach { replies += suspend { it } }
    }

    private fun review(scope: String) = FfiDiscardReply.Review(scope = scope, items = listOf(kept), files = files)

    @Test
    fun clearingHistoryIsNoDiscardAndLeavesTheOpenPickerAlone() = runTest {
        val h = Harness(this)
        h.controller.clearHistory(listOf("finished.flac"))
        h.controller.dismiss(listOf("failed.flac"))
        advanceUntilIdle()
        assertEquals(listOf("clear [finished.flac]", "dismiss [failed.flac]"), h.asked)
        assertEquals(h.pickers, h.state.value.matchPickers)
        assertNull(h.state.value.discardReview)
    }

    @Test
    fun aSongIsStoppedOnceAndItsRowSaysWhyThatWasRefused() = runTest {
        val h = Harness(this)
        h.state.update { it.copy(showTransfersSheet = true, transferSnapshot = listed(song("a"), song("b"))) }
        h.stops += suspend { throw FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = false) }
        val songs = listOf("a", "b").map { song(it) }
        h.controller.stop(songs)
        h.controller.stop(songs.take(1))
        assertEquals(setOf("a.flac", "b.flac"), h.state.value.stoppingTransfers)
        advanceUntilIdle()
        assertEquals(listOf("stop [a.flac, b.flac]"), h.asked)
        assertEquals(emptySet<String>(), h.state.value.stoppingTransfers)
        val refusal = TransferRefusal(TransferRequest.STOP, "moved on")
        assertEquals(mapOf("a.flac" to refusal, "b.flac" to refusal), h.state.value.transferRefusals)
        assertEquals(emptyList<String>(), h.notices)

        // Another try starts without the last reason.
        h.stops += suspend { }
        h.controller.stop(songs.take(1))
        assertEquals(mapOf("b.flac" to refusal), h.state.value.transferRefusals)
        advanceUntilIdle()
        assertEquals("stop [a.flac]", h.asked.last())
    }

    @Test
    fun aRefusedStopIsANoticeWhileNoCardCanSayIt() = runTest {
        val h = Harness(this)
        val songs = listOf(song("a"), song("b"))
        h.stops += suspend { throw FfiException.ServerHttp(500u, "panic at main.rs") }
        h.controller.stop(songs)
        advanceUntilIdle()
        assertEquals(listOf("again"), h.notices)

        // An open list has no cards either while it is not connected.
        h.state.update { it.copy(showTransfersSheet = true, transferSnapshot = listed(freshness = FfiFreshness.STALE)) }
        h.stops += suspend { throw FfiException.Http("no route") }
        h.controller.stop(songs)
        advanceUntilIdle()
        assertEquals(listOf("again", "again"), h.notices)
    }

    @Test
    fun aRefusalThatFindsNoRowToStopIsANoticeAndStaysWithNoDownload() = runTest {
        val loading = song("a")
        val over = loading.copy(state = FfiTransferState.CANCELLED, canCancel = false)
        for (without in listOf(listed(over), listed(song("b")))) {
            val h = Harness(this)
            h.state.update { it.copy(showTransfersSheet = true, transferSnapshot = listed(loading)) }
            h.stops += suspend {
                h.state.update { it.withTransfers(without) }
                throw FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = false)
            }
            h.controller.stop(listOf(loading))
            advanceUntilIdle()
            assertEquals(listOf("moved on"), h.notices)
            assertEquals(emptyMap<String, TransferRefusal>(), h.state.value.transferRefusals)
            // The same file loads again.
            h.state.update { it.withTransfers(listed(loading)) }
            assertEquals(emptyMap<String, TransferRefusal>(), h.state.value.transferRefusals)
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
            val loading = song("a")
            val asks = listOf<() -> Unit>(
                { h.stops += suspend { signOut() }; h.controller.stop(listOf(loading)) },
                { h.stops += suspend { signOut() }; h.controller.checkLibrary(listOf(loading.item)) },
                { h.replies += suspend { signOut(); review("s1") }; h.controller.openReview(kept, "Night Garden") },
                {
                    h.replies += suspend { review("s1") }
                    h.replies += suspend { signOut(); FfiDiscardReply.Discarded(deleted = 2u, left = emptyList()) }
                    h.controller.openReview(kept, "Night Garden")
                    advanceUntilIdle()
                    h.controller.confirm()
                },
            )
            for (ask in asks) {
                h.state.value = AppUiState(showTransfersSheet = true, transferSnapshot = listed(loading))
                ask()
                advanceUntilIdle()
                assertEquals(signedOut, h.state.value)
            }
            assertEquals(emptyList<String>(), h.notices)
            assertEquals(emptyList<Pair<String, Int>>(), h.discarded)
        }
    }

    @Test
    fun aLookAtTheLibrarySaysOnItsRowsWhyItWasRefusedAndAsksForNothingElse() = runTest {
        val h = Harness(this)
        val shown = lookedFor(missing("a"), missing("b"), offer = FfiCheckOffer.READY)
        h.state.update { it.copy(showTransfersSheet = true, transferSnapshot = shown) }
        h.stops += suspend { throw FfiException.ServerHttp(500u, "panic at main.rs") }
        h.controller.checkLibrary(listOf("a.flac", "b.flac"))
        advanceUntilIdle()
        val refusal = TransferRefusal(TransferRequest.CHECK_LIBRARY, "again")
        assertEquals(mapOf("a.flac" to refusal, "b.flac" to refusal), h.state.value.transferRefusals)
        assertEquals(emptyList<String>(), h.notices)

        h.stops += suspend { }
        h.controller.checkLibrary(listOf("a.flac", "b.flac"))
        assertEquals(emptyMap<String, TransferRefusal>(), h.state.value.transferRefusals)
        advanceUntilIdle()
        h.controller.forgetLooks()
        advanceUntilIdle()
        assertEquals(listOf("look [a.flac, b.flac]", "look [a.flac, b.flac]", "forget looks"), h.asked)
    }

    @Test
    fun whyALookWasRefusedGoesWhenTheSongIsFoundOrLookedForAgain() {
        val miss = missing("a")
        val refusals = mapOf("a.flac" to TransferRefusal(TransferRequest.CHECK_LIBRARY, "again"))
        fun left(snapshot: FfiTransferSnapshot) =
            AppUiState(transferRefusals = refusals).withTransfers(snapshot).transferRefusals
        assertEquals(refusals, left(lookedFor(miss, offer = FfiCheckOffer.READY)))
        assertEquals(emptyMap<String, TransferRefusal>(), left(lookedFor(miss, offer = FfiCheckOffer.RUNNING)))
        assertEquals(emptyMap<String, TransferRefusal>(), left(listed(miss.copy(state = FfiTransferState.IN_LIBRARY))))
    }

    @Test
    fun aReasonGoesWhenItsDownloadMovesOn() {
        val loading = song("a")
        val stop = TransferRefusal(TransferRequest.STOP, "again")
        val import = TransferRefusal(TransferRequest.IMPORT, "no fit")
        val state = AppUiState(transferRefusals = mapOf("a.flac" to stop, "k.flac" to import))
        val asked = state.withTransfers(listed(loading, song("k"), kept = setOf("k.flac")))
        assertEquals(state.transferRefusals, asked.transferRefusals)
        val over = loading.copy(state = FfiTransferState.CANCELLED, canCancel = false)
        assertEquals(
            mapOf("k.flac" to import),
            state.withTransfers(listed(over, song("k"), kept = setOf("k.flac"))).transferRefusals,
        )
        assertEquals(mapOf("a.flac" to stop), state.withTransfers(listed(loading)).transferRefusals)
        assertEquals(emptyMap<String, TransferRefusal>(), state.withTransfers(listed(over)).transferRefusals)
        // Until a list is up to date, it says nothing about a download.
        for (freshness in FfiFreshness.entries - FfiFreshness.LIVE) {
            val old = listed(over, freshness = freshness)
            assertEquals(state.transferRefusals, state.withTransfers(old).transferRefusals)
            val refused = AppUiState(transferSnapshot = old.copy(groups = listed(loading).groups), showTransfersSheet = true)
            assertEquals(emptyMap<String, TransferRefusal>(), refused.withRefusal(listOf("a.flac"), stop).transferRefusals)
            assertFalse(refused.copy(transferRefusals = mapOf("a.flac" to stop)).says(listOf("a.flac"), stop))
        }
    }

    @Test
    fun aChoiceOutlivesALostConnectionAndAMovedRowButNotItsDownload() {
        val draft = MatchDraft.of(matches(edition("r1"))).copy(picked = edition("r1").key)
        val open = mapOf("k.flac" to MatchPickerUiState(draft, isOpen = true))
        val state = AppUiState(matchPickers = open)
        val song = song("k")
        fun pickers(item: FfiTransferItem?, kept: Boolean = false, connected: Boolean = true) = state.withTransfers(
            listed(
                *listOfNotNull(item).toTypedArray(), kept = setOf("k.flac").filter { kept }.toSet(),
                freshness = if (connected) FfiFreshness.LIVE else FfiFreshness.STALE,
            ),
        ).matchPickers
        val unsure = song.copy(state = FfiTransferState.NEEDS_MATCH)
        assertEquals(open, pickers(unsure, kept = true))
        assertEquals(open, pickers(null, connected = false))
        assertEquals("on its way back", open, pickers(null))
        // It can come back unsure, but does not open by itself then.
        val closed = open.mapValues { it.value.copy(isOpen = false) }
        assertEquals(closed, pickers(song.copy(state = FfiTransferState.ORGANIZING)))
        for (over in listOf(FfiTransferState.IN_LIBRARY, FfiTransferState.QUEUED, FfiTransferState.CANCELLED)) {
            assertEquals("$over", emptyMap<String, MatchPickerUiState>(), pickers(song.copy(state = over)))
        }
    }

    @Test
    fun whatTheServerTookIsForgottenOnceItIsUnsureAgain() {
        val sent = MatchDraft.of(matches(edition("r1"))).copy(picked = edition("r1").key, isSent = true)
        val state = AppUiState(matchPickers = mapOf("k.flac" to MatchPickerUiState(sent, isOpen = true)))
        val unsure = song("k").copy(state = FfiTransferState.NEEDS_MATCH)
        fun pickers(importSent: Boolean) = state.withTransfers(
            listed(unsure, kept = setOf("k.flac")).let { list ->
                list.copy(groups = list.groups.map { it.copy(importSent = importSent) })
            },
        ).matchPickers
        assertEquals("still on its way", state.matchPickers, pickers(importSent = true))
        assertEquals(emptyMap<String, MatchPickerUiState>(), pickers(importSent = false))
    }

    @Test
    fun aDiscardWaitsForItsReviewAndGoesOutOnce() = runTest {
        val h = Harness(this)
        h.reply(review("s1"), FfiDiscardReply.Discarded(deleted = 2u, left = emptyList()))
        h.controller.openReview(kept, "Night Garden")
        h.controller.confirm()
        advanceUntilIdle()
        assertEquals(listOf("preview $kept"), h.asked)
        assertEquals(DiscardStep.Review("s1", files), h.step)

        h.controller.confirm()
        h.controller.confirm()
        h.controller.closeReview()
        assertEquals(DiscardStep.Deleting(files), h.step)
        advanceUntilIdle()
        assertEquals(listOf("preview $kept", "discard $kept s1"), h.asked)
        assertNull(h.state.value.discardReview)
        assertEquals(listOf("Night Garden" to 2), h.discarded)
        assertEquals(h.pickers, h.state.value.matchPickers)
    }

    @Test
    fun filesThatChangedAreReviewedAgainBeforeAnyIsDeleted() = runTest {
        val h = Harness(this)
        h.reply(review("s1"), review("s2"), review("s2"), FfiDiscardReply.Discarded(1u, files.take(1)))
        h.controller.openReview(kept, "Night Garden")
        advanceUntilIdle()
        h.controller.confirm()
        advanceUntilIdle()
        assertEquals(DiscardStep.Changed, h.step)
        // A second press confirms nothing.
        h.controller.confirm()
        advanceUntilIdle()
        assertEquals(DiscardStep.Changed, h.step)
        assertEquals("discard $kept s1", h.asked.last())

        h.controller.checkAgain()
        advanceUntilIdle()
        assertEquals(DiscardStep.Review("s2", files), h.step)
        h.controller.confirm()
        advanceUntilIdle()
        assertEquals("discard $kept s2", h.asked.last())
        assertEquals(DiscardStep.Left(1, files.take(1)), h.step)
        assertEquals(emptyList<Pair<String, Int>>(), h.discarded)
    }

    @Test
    fun aServerWithoutTheReviewIsAskedForNothingElse() = runTest {
        for ((reply, step) in listOf(
            FfiDiscardReply.Unsupported to DiscardStep.Unsupported,
            FfiDiscardReply.Gone to DiscardStep.Gone,
        )) {
            val h = Harness(this)
            h.reply(reply)
            h.controller.openReview(kept, "Night Garden")
            advanceUntilIdle()
            h.controller.confirm()
            h.controller.checkAgain()
            advanceUntilIdle()
            assertEquals(step, h.step)
            assertEquals(listOf("preview $kept"), h.asked)
        }
    }

    @Test
    fun anUnansweredDiscardIsCheckedBeforeItIsTriedAgain() = runTest {
        val h = Harness(this)
        h.reply(review("s1"), FfiDiscardReply.Unconfirmed)
        h.replies += suspend { throw FfiException.Http("connection reset") }
        h.reply(FfiDiscardReply.Gone)
        h.controller.openReview(kept, "Night Garden")
        advanceUntilIdle()
        h.controller.confirm()
        advanceUntilIdle()
        assertEquals(DiscardStep.Unconfirmed, h.step)

        h.controller.confirm()
        h.controller.checkAgain()
        advanceUntilIdle()
        assertEquals(DiscardStep.Refused(unreachable = true), h.step)
        h.controller.checkAgain()
        advanceUntilIdle()
        assertEquals(DiscardStep.Gone, h.step)
        assertEquals(1, h.asked.count { it.startsWith("discard") })
    }

    @Test
    fun aLateAnswerLeavesTheNextReviewAlone() = runTest {
        val h = Harness(this)
        val late = CompletableDeferred<FfiDiscardReply>()
        h.replies += suspend { late.await() }
        h.reply(review("s2"), FfiDiscardReply.Discarded(2u, emptyList()))
        h.controller.openReview(kept, "Night Garden")
        advanceUntilIdle()
        h.controller.closeReview()
        h.controller.openReview(kept, "Night Garden")
        advanceUntilIdle()
        late.complete(review("s1"))
        advanceUntilIdle()
        assertEquals(DiscardStep.Review("s2", files), h.step)
        h.controller.closeReview()
        assertNull(h.state.value.discardReview)
    }
}
