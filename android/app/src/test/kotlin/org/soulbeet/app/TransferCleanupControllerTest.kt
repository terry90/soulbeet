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
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.data.TransferCleanupController
import org.soulbeet.core.FfiDiscardReply
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
class TransferCleanupControllerTest {
    private val kept = "Hollow Pines/Night Garden/01.flac"
    private val files = listOf("01 Cold Frame.flac", "02 Greenhouse Radio.flac")

    private inner class Harness(scope: TestScope) {
        val asked = mutableListOf<String>()
        val replies = ArrayDeque<suspend () -> FfiDiscardReply>()
        val discarded = mutableListOf<Pair<String, Int>>()
        val picker = MatchPickerUiState(itemKey = "other.flac")
        val state = MutableStateFlow(AppUiState(matchPickerState = picker))
        val stopFailures = mutableListOf<Throwable>()
        val stops = ArrayDeque<suspend () -> Unit>()
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun cancelDownload(id: String, source: String, backend: String?) {
                asked += "stop $id $source $backend"
                stops.removeFirst()()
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
            onDiscarded = { title, deleted -> discarded += title to deleted },
            onStopFailed = { stopFailures += it },
            ioDispatcher = StandardTestDispatcher(scope.testScheduler),
        )
        val step get() = state.value.discardReview?.step

        fun reply(vararg next: FfiDiscardReply) = next.forEach { replies += suspend { it } }
    }

    private fun song(id: String) = FfiTransferItem(
        id = id, item = "$id.flac", source = "peer", backend = "slskd", batchId = null, batchLabel = null,
        title = id, artist = "", state = FfiTransferState.DOWNLOADING, progress = 1.0, speedBps = 0.0,
        sizeBytes = 1uL, transferredBytes = 0uL, error = null, skipReason = null, candidateCount = null,
        canCancel = true, needsAttention = false, isActive = true, isWaiting = false,
    )

    private fun review(scope: String) = FfiDiscardReply.Review(scope = scope, items = listOf(kept), files = files)

    @Test
    fun clearingHistoryIsNoDiscardAndLeavesTheOpenPickerAlone() = runTest {
        val h = Harness(this)
        h.controller.clearHistory(listOf("finished.flac"))
        h.controller.dismiss(listOf("failed.flac"))
        advanceUntilIdle()
        assertEquals(listOf("clear [finished.flac]", "dismiss [failed.flac]"), h.asked)
        assertEquals(h.picker, h.state.value.matchPickerState)
        assertNull(h.state.value.discardReview)
    }

    @Test
    fun aSongIsStoppedOnceAndTheReasonOfARefusalIsToldOnce() = runTest {
        val h = Harness(this)
        val refusal = FfiException.TransferRefused(FfiTransferRefusal.MOVED_ON, gone = false)
        repeat(2) { h.stops += suspend { throw refusal } }
        val songs = listOf("a", "b").map { song(it) }
        h.controller.stop(songs)
        h.controller.stop(songs.take(1))
        advanceUntilIdle()
        assertEquals(listOf("stop a peer slskd", "stop b peer slskd"), h.asked)
        assertEquals(listOf<Throwable>(refusal), h.stopFailures)

        h.stops += suspend { }
        h.controller.stop(songs.take(1))
        advanceUntilIdle()
        assertEquals(3, h.asked.size)
        assertEquals(1, h.stopFailures.size)
    }

    @Test
    fun aSongThatEndsWhileOthersAreStoppedIsLeftAlone() = runTest {
        val h = Harness(this)
        val listed = { songs: List<FfiTransferItem> ->
            h.state.update {
                it.copy(
                    transferSnapshot = FfiTransferSnapshot(
                        connected = true, items = songs, groups = emptyList(), history = emptyList(),
                        activeCount = 0u, needsAttentionCount = 0u,
                    ),
                )
            }
        }
        val songs = listOf("a", "b", "c").map { song(it) }
        listed(songs)
        val ended = songs[1].copy(state = FfiTransferState.IN_LIBRARY, canCancel = false)
        h.stops += suspend { listed(listOf(songs[0], ended, songs[2].copy(id = "c2", source = "peer2"))) }
        h.stops += suspend { }
        h.controller.stop(songs)
        advanceUntilIdle()
        assertEquals(listOf("stop a peer slskd", "stop c2 peer2 slskd"), h.asked)
        assertEquals(emptyList<Throwable>(), h.stopFailures)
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
        assertEquals(h.picker, h.state.value.matchPickerState)
    }

    @Test
    fun filesThatChangedAreShownAgainBeforeAnyIsDeleted() = runTest {
        val h = Harness(this)
        h.reply(review("s1"), review("s2"), FfiDiscardReply.Discarded(1u, files.take(1)))
        h.controller.openReview(kept, "Night Garden")
        advanceUntilIdle()
        h.controller.confirm()
        advanceUntilIdle()
        assertEquals(DiscardStep.Review("s2", files, changed = true), h.step)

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
