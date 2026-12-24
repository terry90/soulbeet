package org.soulbeet.app.ui.components

import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.inspector.WindowInspector
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.time.Duration

/** Fingers and keys come through the window here, as on a phone. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class PressPlaceTest {
    @get:Rule val compose = createComposeRule()

    private val counted = mutableListOf<String>()

    @Composable
    private fun Stands(name: String, place: PressPlace, onPress: () -> Unit = {}) {
        Box(
            Modifier.size(240.dp).testTag(name).clickable {
                if (place.press()) {
                    counted += name
                    onPress()
                }
            },
        )
    }

    /** One press at the place, after which `second` stands there. */
    private fun first(around: @Composable (@Composable () -> Unit) -> Unit) {
        counted.clear()
        compose.setContent {
            val place = remember { PressPlace() }
            var isOver by remember { mutableStateOf(false) }
            if (!isOver) Stands("first", place) { isOver = true }
            if (isOver) around { Stands("second", place) }
        }
        compose.waitForIdle()
        touch(MotionEvent.ACTION_DOWN)
        touch(MotionEvent.ACTION_UP)
        assertEquals(listOf("first"), counted)
        counted.clear()
    }

    private fun pass(ms: Long) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms))
        compose.waitForIdle()
    }

    private var down = 0L

    private fun send(event: (View) -> Unit) {
        compose.runOnUiThread { event(WindowInspector.getGlobalWindowViews().last()) }
        compose.waitForIdle()
    }

    private fun touch(action: Int) {
        val stands = hasTestTag("first") or hasTestTag("second")
        val (x, y) = compose.onNode(stands).fetchSemanticsNode().boundsInWindow.center
        send { window ->
            val now = SystemClock.uptimeMillis()
            if (action == MotionEvent.ACTION_DOWN) down = now
            window.dispatchTouchEvent(MotionEvent.obtain(down, now, action, x, y, 0))
        }
    }

    private fun hold(action: Int, repeat: Int = 0) = send { window ->
        val now = SystemClock.uptimeMillis()
        if (action == KeyEvent.ACTION_DOWN && repeat == 0) down = now
        window.dispatchKeyEvent(KeyEvent(down, now, action, KeyEvent.KEYCODE_DPAD_CENTER, repeat))
    }

    private fun held(after: Long, downFor: Long, send: (Boolean) -> Unit): List<String> {
        pass(after)
        send(true)
        pass(downFor)
        send(false)
        return counted.toList()
    }

    private val finger = { isDown: Boolean -> touch(if (isDown) MotionEvent.ACTION_DOWN else MotionEvent.ACTION_UP) }
    private val key = { isDown: Boolean -> hold(if (isDown) KeyEvent.ACTION_DOWN else KeyEvent.ACTION_UP) }

    @Test
    fun aPressTellsHowLongItIsHeld() {
        val held = mutableListOf<ULong>()
        compose.setContent {
            FollowPresses()
            Box(Modifier.size(240.dp).testTag("first").clickable { held += pressHeldMs() })
        }
        pass(20)
        for (downFor in listOf(40L, 700L)) {
            touch(MotionEvent.ACTION_DOWN)
            pass(downFor)
            touch(MotionEvent.ACTION_UP)
        }
        // A screen reader has no finger on it.
        compose.onNodeWithTag("first").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(listOf(40uL, 700uL, 0uL), held)
    }

    @Test
    fun aFingerThatWentDownTooEarlyDoesNothingHoweverLongItIsHeld() {
        first { it() }
        assertEquals(emptyList<String>(), held(after = 100, downFor = 450, finger))
        assertEquals("a new press", listOf("second"), held(after = 600, downFor = 50, finger))
    }

    @Test
    fun aFingerThatWentDownLaterCountsHoweverShortItIs() {
        first { it() }
        assertEquals(listOf("second"), held(after = 600, downFor = 30, finger))
    }

    @Test
    fun aDialogThatTheFirstPressOpensKnowsItToo() {
        first { Dialog(onDismissRequest = {}) { it() } }
        assertEquals(emptyList<String>(), held(after = 100, downFor = 450, finger))
        assertEquals(listOf("second"), held(after = 600, downFor = 50, finger))
    }

    // Without native graphics no touch finds its way into a sheet.
    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @OptIn(ExperimentalMaterial3Api::class)
    fun aSheetThatTheFirstPressOpensKnowsItToo() {
        first { ModalBottomSheet(onDismissRequest = {}) { it() } }
        assertEquals(emptyList<String>(), held(after = 100, downFor = 450, finger))
        assertEquals(listOf("second"), held(after = 600, downFor = 50, finger))
    }

    @Test
    fun aKeyCountsFromItsFirstMoment() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        first { it() }
        compose.onNodeWithTag("second").requestFocus()
        pass(100)
        hold(KeyEvent.ACTION_DOWN)
        pass(400)
        hold(KeyEvent.ACTION_DOWN, repeat = 1)
        assertEquals(emptyList<String>(), held(after = 50, downFor = 0) { if (!it) key(false) })
        assertEquals(listOf("second"), held(after = 600, downFor = 50, key))
    }

    @Test
    fun aClickWithoutAFingerCountsFromItself() {
        first { it() }
        val click = { compose.onNodeWithTag("second").performSemanticsAction(SemanticsActions.OnClick) }
        pass(300)
        click()
        assertEquals(emptyList<String>(), counted)
        pass(600)
        click()
        assertEquals(listOf("second"), counted)
    }
}
