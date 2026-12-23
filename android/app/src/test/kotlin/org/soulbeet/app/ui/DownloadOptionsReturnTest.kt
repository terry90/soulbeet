package org.soulbeet.app.ui

import android.os.Looper
import android.provider.Settings
import android.view.Choreographer
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.ComponentDialog
import androidx.activity.compose.setContent
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import androidx.core.view.children
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ActivityController
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowChoreographer
import org.robolectric.shadows.ShadowDialog
import org.soulbeet.app.FakeSourcePick
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.driftwoodCodes
import org.soulbeet.app.pickCard
import org.soulbeet.app.pickReason
import org.soulbeet.app.pickResult
import org.soulbeet.app.pickSongs
import org.soulbeet.app.pickView
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DownloadOptionsSheet
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickHeading
import org.soulbeet.core.FfiPickMissing
import org.soulbeet.core.FfiPickSong
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.FfiPickWhy
import java.time.Duration

/**
 * Uses the frame clock of the app. The one of the Compose tests starts the effects of a row that
 * scrolls into sight before the row is laid out, which no phone does.
 */
@RunWith(RobolectricTestRunner::class)
@OptIn(ExperimentalComposeUiApi::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DownloadOptionsReturnTest {
    private var isDrawing = true

    /** What came to the main thread and nobody caught, which ends the app on a phone. */
    private val faults = mutableListOf<Throwable>()

    @Before
    fun catchFaults() {
        Looper.getMainLooper().thread.setUncaughtExceptionHandler { _, fault -> faults += fault }
    }

    @After
    fun stopDrawing() {
        isDrawing = false
        animate(1f)
        // Compose keeps one clock for all tests, and a frame that never came would stop it for good.
        ShadowChoreographer.setPaused(true)
        rest()
        Looper.getMainLooper().thread.uncaughtExceptionHandler = null
    }

    private fun songs(tag: String, missing: Int? = null) = (1..12).map { nth ->
        val state = if (nth == missing) FfiPickSongState.NOT_SHARED else FfiPickSongState.QUEUED
        FfiPickSong("$tag $nth", "$tag $nth", "$tag $nth.flac", 200u, 1_000uL, state)
    }

    private val result = pickView(
        listOf(
            pickCard(songs = songs("First"), best = true),
            pickCard(service = "Internet Archive", songs = songs("Second", missing = 2)),
        ),
        bar = pickResult(FfiPickHeading.NEEDS_SOURCE, pickReason(FfiPickWhy.NotShared), otherSource = 1),
    )
    private val otherSource = pickView(
        cards = listOf(pickCard(service = "Direct Connect", songs = pickSongs(FfiPickSongState.TICKED).take(1))),
        bar = FfiPickBar.Choose(1u, listOf("Direct Connect"), nameServices = false, folderMissing = false),
        otherSource = FfiPickMissing("Second 2", 1u, 23u),
    )

    private fun roots(view: View): List<ViewRootForTest> = when (view) {
        is ViewRootForTest -> listOf(view)
        is ViewGroup -> view.children.toList().flatMap(::roots)
        else -> emptyList()
    }

    private fun sheet() = roots(ShadowDialog.getLatestDialog().window!!.decorView)

    /** Lays out in every frame, as drawing does on a phone. */
    private fun drawEveryFrame() {
        ShadowChoreographer.setFrameDelay(Duration.ofMillis(FRAME_MS))
        ShadowChoreographer.setPaused(true)
        val post = Choreographer::class.java
            .getDeclaredMethod("postCallback", Int::class.java, Runnable::class.java, Any::class.java)
            .apply { isAccessible = true }
        val frame = object : Runnable {
            override fun run() {
                if (!isDrawing) return
                if (ShadowDialog.getLatestDialog() != null) sheet().forEach { it.measureAndLayoutForTest() }
                post.invoke(Choreographer.getInstance(), TRAVERSAL, this, null)
            }
        }
        post.invoke(Choreographer.getInstance(), TRAVERSAL, frame, null)
    }

    private fun animate(speed: Float) {
        val settings = InstrumentationRegistry.getInstrumentation().targetContext.contentResolver
        Settings.Global.putFloat(settings, Settings.Global.ANIMATOR_DURATION_SCALE, speed)
    }

    private fun rest() {
        Snapshot.sendApplyNotifications()
        repeat(100) { shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(FRAME_MS)) }
        faults.firstOrNull()?.let { throw AssertionError("The app has ended.", it) }
    }

    private fun nodes() = sheet().flatMap { it.semanticsOwner.getAllSemanticsNodes(mergingEnabled = true) }

    private fun texts(of: List<SemanticsNode>) =
        of.flatMap { node -> node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } }

    private fun page() = texts(nodes())

    private fun focused() = texts(nodes().filter { it.config.getOrNull(SemanticsProperties.Focused) == true })

    private val pick = FakeSourcePick().apply { opener = "Second 2" }
    private val shown = mutableStateOf(SourcePickUi(SourcePickFor("driftwood", driftwoodCodes), result, pick))

    private fun turnTo(view: FfiPickView) {
        shown.value = shown.value.copy(view = view)
        rest()
    }

    private fun ActivityController<ComponentActivity>.showSheet() {
        get().setContent {
            SoulbeetTheme {
                DownloadOptionsSheet(
                    shown.value, isLive = true, offlineOnly = false, onViewTransfers = {}, onDismiss = { pick.asked += "close" },
                )
            }
        }
        rest()
    }

    private fun scrollTo(index: Int) {
        nodes().firstNotNullOf { it.config.getOrNull(SemanticsActions.ScrollToIndex)?.action }.invoke(index)
        rest()
    }

    private fun scrollBy(pixels: Float) {
        val list = nodes().first { SemanticsActions.ScrollToIndex in it.config }
        list.config[SemanticsActions.ScrollBy].action!!.invoke(0f, pixels)
        rest()
    }

    /** How far the list is scrolled, as a lazy list tells it. */
    private fun place(): Int {
        val list = nodes().first { SemanticsActions.ScrollToIndex in it.config }
        return list.config[SemanticsProperties.VerticalScrollAxisRange].value().toInt()
    }

    /** The app starts its window anew in the other direction, and the pages live on outside of it. */
    private fun ActivityController<ComponentActivity>.turnPhone(qualifiers: String, text: Float) {
        RuntimeEnvironment.setQualifiers(qualifiers)
        RuntimeEnvironment.setFontScale(text)
        // The new window has to get its first frame by itself, so nothing may wait for one.
        isDrawing = false
        ShadowChoreographer.setPaused(false)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(FRAME_MS))
        recreate()
        isDrawing = true
        drawEveryFrame()
        showSheet()
    }

    @Test
    fun aTurnedPhoneKeepsThePageInEveryStep() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        // One without an end would ask for frames for ever while the phone is turned.
        animate(0f)
        drawEveryFrame()
        val choice = listOf(
            pickCard(songs = songs("First").map { it.copy(state = FfiPickSongState.TICKED) }, best = true),
            pickCard(service = "Internet Archive", songs = songs("Second", missing = 2)),
        )
        val steps = mapOf(
            "chosen" to (pickView(choice) to "Download (12)"),
            "sending" to (pickView(choice, sending = true) to "Starting…"),
            "result" to (result to "Choose another source"),
            "other source" to (otherSource to "Download (1)"),
            "other source, sending" to (otherSource.copy(sending = true) to "Starting…"),
            "nothing found" to (pickView(emptyList(), nothingFound = true) to "Search again"),
        )
        for (text in listOf(1f, 2f)) for ((step, expected) in steps) {
            val (view, button) = expected
            RuntimeEnvironment.setQualifiers(UPRIGHT)
            RuntimeEnvironment.setFontScale(text)
            shown.value = shown.value.copy(view = view)
            pick.asked.clear()
            val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup()
            activity.showSheet()
            // Below one short source there is nothing to scroll to.
            val isLong = view.cards.size > 1
            if (view.cards.isNotEmpty()) scrollTo(view.cards.size)
            if (isLong) scrollBy(INTO_THE_SOURCE)
            val place = place()
            for (way in listOf(ON_ITS_SIDE, UPRIGHT)) {
                activity.turnPhone(way, text)
                val name = "$step at $text, $way"
                assertTrue(name, ShadowDialog.getLatestDialog().isShowing)
                assertTrue("$name: ${page()}", button in page())
                assertEquals(name, emptyList<String>(), pick.asked)
                if (isLong) assertEquals(name, place / LIST_ITEM, place() / LIST_ITEM)
            }
            activity.pause().stop().destroy()
        }
    }

    @Test
    fun anAnswerThatComesWhileThePhoneIsTurnedIsShown() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        // One without an end would ask for frames for ever while the phone is turned.
        animate(0f)
        drawEveryFrame()
        shown.value = shown.value.copy(view = otherSource.copy(sending = true))
        for (text in listOf(1f, 2f)) {
            val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup()
            RuntimeEnvironment.setFontScale(text)
            activity.showSheet()
            shown.value = shown.value.copy(view = result)
            activity.turnPhone(ON_ITS_SIDE, text)
            assertTrue("${page()}", "2 queued, 1 needs a source" in page())
            turnTo(otherSource)
            turnTo(otherSource.copy(sending = true))
            turnTo(result)
            assertEquals("2 queued, 1 needs a source", focused().firstOrNull())
            activity.pause().stop().destroy()
        }
    }

    @Test
    fun aSongOutOfSightGetsTheFocusBack() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        drawEveryFrame()
        Robolectric.buildActivity(ComponentActivity::class.java).setup().showSheet()
        turnTo(otherSource)
        assertEquals(listOf("Choose another source"), focused())
        (ShadowDialog.getLatestDialog() as ComponentDialog).onBackPressedDispatcher.onBackPressed()
        assertEquals(listOf("leave"), pick.asked)
        turnTo(result)
        assertEquals("Second 2", focused().first())
    }

    private companion object {
        const val FRAME_MS = 16L

        /** What a lazy list says of its place for each item before it. */
        const val LIST_ITEM = 500

        /** More than the head is high, less than a source. */
        const val INTO_THE_SOURCE = 400f
        const val UPRIGHT = "en-w390dp-h844dp-port-xhdpi"
        const val ON_ITS_SIDE = "en-w844dp-h390dp-land-xhdpi"

        /** Choreographer.CALLBACK_TRAVERSAL. */
        const val TRAVERSAL = 3
    }
}
