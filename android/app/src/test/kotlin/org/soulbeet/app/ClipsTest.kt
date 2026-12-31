package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiClipAnswer
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiClipPhase
import org.soulbeet.core.FfiClipReport.ENDED
import org.soulbeet.core.FfiClipReport.FAILED
import org.soulbeet.core.FfiClipReport.INTERRUPTED
import org.soulbeet.core.FfiClipReport.READY
import org.soulbeet.core.FfiClipReport.SOUNDING
import org.soulbeet.core.FfiRowClip
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class ClipsTest {
    private val phone = FakeClipPhone()
    private val asks = mutableListOf<Pair<FfiClipAsk, CompletableDeferred<FfiClipAnswer>>>()
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override suspend fun findClips(ask: FfiClipAsk) =
            CompletableDeferred<FfiClipAnswer>().also { asks += ask to it }.await()
    }
    private lateinit var clips: Clips

    private fun test(body: suspend TestScope.() -> Unit) = runTest {
        clips = Clips(
            backgroundScope, { StandardTestDispatcher(testScheduler) }, { core }, { phone }, { phone }, { "FR" }, { currentTime },
        )
        body()
    }

    private fun TestScope.pass(ms: Long) {
        advanceTimeBy(ms)
        runCurrent()
    }

    private fun state(key: String, view: Long = MUSIC_RESULTS) = clips.ui.value.rows[view]?.get(key)?.state
    private val phase get() = clips.ui.value.live?.phase

    /** The results of a search with a preview for [ready]. */
    private fun TestScope.results(vararg ready: String, music: Boolean = true, editions: Map<String, String> = emptyMap()) {
        clips.show(MUSIC_RESULTS)
        clips.list(MUSIC_RESULTS, "phuket", true, setOf("a", "b", "c"))
        clips.see(MUSIC_RESULTS, listOf("a", "b", "c"))
        pass(400)
        asks.last().second.complete(clipAnswer(ready.toList(), editions = editions))
        runCurrent()
        phone.isUnderWay = music
        phone.told.clear()
    }

    private fun sounding(key: String = "a", attempt: Int = 1) {
        clips.tap(MUSIC_RESULTS, key)
        phone.says(attempt, READY, SOUNDING)
        phone.told.clear()
    }

    @Test
    fun theServerIsAskedOnceForWhatIsSeenWhenItStandsStill() = test {
        clips.show(MUSIC_RESULTS)
        clips.list(MUSIC_RESULTS, "phu", false, setOf("a", "b"))
        clips.see(MUSIC_RESULTS, listOf("a"))
        pass(5_000)
        assertEquals("somebody still types", 0, asks.size)

        clips.list(MUSIC_RESULTS, "phuket", true, setOf("a", "b", "c"))
        pass(399)
        clips.see(MUSIC_RESULTS, listOf("a", "b"))
        pass(399)
        assertEquals(0, asks.size)
        assertEquals(FfiRowClip.WAITING, state("a"))
        pass(1)
        assertEquals(FfiClipAsk(listOf("a", "b"), "FR", "phuket"), asks.single().first)
        asks.single().second.complete(clipAnswer(listOf("a")))
        pass(60_000)
        assertEquals(listOf(FfiRowClip.READY, FfiRowClip.NONE, FfiRowClip.WAITING), listOf("a", "b", "c").map(::state))
        assertEquals("the others are out of sight", 1, asks.size)
        assertFalse("${clips.ui.value}", "example" in "${clips.ui.value}")
        assertEquals("nothing is loaded before a tap", emptyList<String>(), phone.told)

        clips.see(MUSIC_RESULTS, listOf("b", "c"))
        pass(400)
        assertEquals(listOf("c"), asks.last().first.keys)
    }

    @Test
    fun aServerThatFailsIsLeftAloneForAWhile() = test {
        clips.show(MUSIC_RESULTS)
        clips.list(MUSIC_RESULTS, null, true, setOf("a"))
        clips.see(MUSIC_RESULTS, listOf("a"))
        pass(400)
        asks.single().second.completeExceptionally(IllegalStateException("no connection"))
        pass(29_999)
        assertEquals(FfiRowClip.WAITING, state("a"))
        assertEquals(1, asks.size)
        pass(1)
        asks[1].second.complete(clipAnswer(later = listOf("a")))
        pass(4_999)
        assertEquals(2, asks.size)
        pass(1)
        assertEquals(3, asks.size)
    }

    @Test
    fun onlyTheViewInFrontAsksAndWhatIsGoneHearsNoLateAnswer() = test {
        clips.show(MUSIC_RESULTS)
        clips.list(MUSIC_RESULTS, "phuket", true, setOf("a"))
        clips.see(MUSIC_RESULTS, listOf("a"))
        clips.show(1L)
        clips.list(1L, null, true, setOf("p"))
        clips.see(1L, listOf("p"))
        pass(1_000)
        assertEquals(listOf(listOf("p")), asks.map { it.first.keys })
        clips.forget(1L)
        clips.show(MUSIC_RESULTS)
        asks[0].second.complete(clipAnswer(listOf("p")))
        pass(1)
        assertNull(state("p", 1L))
        assertEquals(listOf("a"), asks[1].first.keys)
        clips.show(null)
        asks[1].second.complete(clipAnswer(listOf("a")))
        pass(1)
        assertEquals("an answer still counts under a sheet", FfiRowClip.READY, state("a"))

        clips.putAway()
        clips.show(MUSIC_RESULTS)
        clips.list(MUSIC_RESULTS, "other", true, setOf("d"))
        clips.see(MUSIC_RESULTS, listOf("d"))
        pass(60_000)
        assertEquals("nobody looks", 2, asks.size)
        clips.comeBack()
        assertEquals(3, asks.size.also { runCurrent() }.let { asks.size })
    }

    @Test
    fun aTapPlaysAndTheMusicGoesOnAfterIt() = test {
        results("a")
        clips.tap(MUSIC_RESULTS, "a")
        assertEquals(FfiClipPhase.STARTING, phase)
        assertEquals(listOf("https://example.invalid/a.m4a"), phone.addresses)
        pass(179)
        assertEquals(FfiClipPhase.STARTING, phase)
        pass(1)
        assertEquals(FfiClipPhase.BUSY, phase)
        assertEquals("the music plays until the clip is ready", listOf("start 1"), phone.told)
        phone.says(1, READY)
        assertEquals(listOf("start 1", "hold", "sound 1"), phone.told)
        val began = currentTime
        assertTrue(phone.says(1, SOUNDING))
        assertEquals(LiveClip("a", FfiClipPhase.PLAYING, sinceMs = began, lengthMs = 30_000), clips.ui.value.live)
        pass(29_999)
        assertEquals(FfiClipPhase.PLAYING, phase)
        pass(1)
        assertNull(clips.ui.value.live)
        assertEquals(listOf("stop 1", "go on"), phone.told.drop(3))
        assertEquals("nothing starts by itself", 1, phone.addresses.size)
    }

    @Test
    fun aClipIsHeardUpToTheDeadlineAndNeverLater() = test {
        results("a", "b")
        clips.tap(MUSIC_RESULTS, "a")
        pass(1_500)
        assertTrue(phone.says(1, READY, SOUNDING))
        clips.leave()
        phone.told.clear()
        clips.tap(MUSIC_RESULTS, "b")
        pass(1_500)
        assertEquals(FfiClipPhase.BUSY, phase)
        pass(1)
        assertNull(clips.ui.value.live)
        assertEquals("the music was never touched", listOf("start 2", "stop 2"), phone.told)
        assertFalse(phone.says(2, READY))
        assertFalse(phone.says(2, SOUNDING))
        assertEquals("it can be tried again", FfiRowClip.READY, state("b"))
    }

    @Test
    fun aThenBThenStopKeepsTheMusicSilentInBetween() = test {
        results("a", "b")
        sounding("a")
        clips.tap(MUSIC_RESULTS, "b")
        assertFalse("the first one is over", phone.says(1, SOUNDING))
        assertEquals("b", clips.ui.value.live?.key)
        phone.says(2, READY, SOUNDING)
        clips.tap(MUSIC_RESULTS, "b")
        assertEquals(
            listOf("stop 1 for another", "start 2", "stop 1", "sound 2", "stop 2", "go on"),
            phone.told,
        )
    }

    @Test
    fun aSecondTapCancelsAndAFailureCanBeTriedAgain() = test {
        results("a")
        clips.tap(MUSIC_RESULTS, "a")
        clips.tap(MUSIC_RESULTS, "a")
        assertNull(clips.ui.value.live)
        clips.tap(MUSIC_RESULTS, "a")
        phone.says(2, FAILED)
        assertNull(clips.ui.value.live)
        assertEquals(listOf("start 1", "stop 1", "start 2", "stop 2"), phone.told)
        pass(10_000)
        assertEquals("nobody but the listener tries again", 4, phone.told.size)
    }

    @Test
    fun leavingEndsItAndTheMusicGoesOn() = test {
        val ways = mapOf<String, () -> Unit>(
            "another view" to { clips.show(1L) },
            "Sources, another tab or a sheet" to { clips.show(null) },
            "the app put away" to { clips.putAway() },
            "offline" to { clips.setOffline(true) },
            "rows of other words" to { clips.list(MUSIC_RESULTS, "phuket", true, setOf("b")) },
            "its end" to { phone.says(phone.addresses.size, ENDED) },
        )
        results("a")
        for ((name, leave) in ways) {
            sounding("a", attempt = phone.addresses.size + 1)
            leave()
            assertNull(name, clips.ui.value.live)
            assertEquals(name, listOf("stop ${phone.addresses.size}", "go on"), phone.told)
            clips.setOffline(false)
            clips.comeBack()
            clips.show(MUSIC_RESULTS)
            clips.list(MUSIC_RESULTS, "phuket", true, setOf("a", "b", "c"))
        }
    }

    @Test
    fun whateverElseHappensToTheMusicKeepsItAsItIs() = test {
        val ways = mapOf<String, () -> Unit>(
            "the listener chose music" to { clips.cut() },
            "a call or another output" to { phone.says(phone.addresses.size, INTERRUPTED) },
            "another account" to { clips.clear() },
        )
        results("a")
        for ((name, happen) in ways) {
            sounding("a", attempt = phone.addresses.size + 1)
            happen()
            assertNull(name, clips.ui.value.live)
            assertEquals(name, listOf("stop ${phone.addresses.size}"), phone.told)
            clips.show(null)
            assertEquals(name, 1, phone.told.size)
            clips.show(MUSIC_RESULTS)
        }
        assertEquals("nothing is known for the next account", ClipsUi(), clips.ui.value)
    }

    @Test
    fun offlineTheButtonsWaitAndNobodyIsAsked() = test {
        results("a")
        clips.setOffline(true)
        assertEquals(FfiRowClip.WAITING, state("a"))
        clips.tap(MUSIC_RESULTS, "a")
        clips.see(MUSIC_RESULTS, listOf("a", "d"))
        pass(60_000)
        assertEquals(1, asks.size)
        assertEquals(emptyList<String>(), phone.told)
        clips.setOffline(false)
        assertEquals(FfiRowClip.READY, state("a"))
    }

    @Test
    fun theOtherEditionIsKnownBeforeTheTapAndAsLongAsItsPreviewPlays() = test {
        results("a", "b", editions = mapOf("a" to "Phuket (Deluxe)"))
        val rows = clips.ui.value.rows.getValue(MUSIC_RESULTS)
        assertEquals(listOf("Phuket (Deluxe)", null, null), listOf("a", "b", "c").map { rows[it]?.otherEdition })
        clips.tap(MUSIC_RESULTS, "a")
        assertEquals("Phuket (Deluxe)", clips.ui.value.live?.otherEdition)
        phone.says(1, READY, SOUNDING)
        clips.list(MUSIC_RESULTS, "phuket sunrise", true, setOf("a", "b"))
        assertEquals("the row waits for its next answer", RowClip(FfiRowClip.WAITING, null), clips.ui.value.rows[MUSIC_RESULTS]?.get("a"))
        assertEquals("Phuket (Deluxe)", clips.ui.value.live?.otherEdition)
        phone.says(1, ENDED)
        assertNull(clips.ui.value.live)
    }

    @Test
    fun silenceStaysSilenceAfterAClip() = test {
        results("a", music = false)
        clips.tap(MUSIC_RESULTS, "a")
        phone.says(1, READY, SOUNDING, ENDED)
        assertEquals(listOf("start 1", "sound 1", "stop 1"), phone.told)
    }
}
