package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager.LayoutParams
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.hasAnySibling
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.core.view.children
import androidx.test.ext.junit.rules.ActivityScenarioRule
import java.io.File
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertTrue
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.soulbeet.app.R
import kotlin.math.roundToInt

/** Robolectric creates the dialog without the focus event Android sends to the foreground window. */
internal fun ComposeTestRule.focusSheet() {
    runOnIdle { WindowInspector.getGlobalWindowViews().last().dispatchWindowFocusChanged(true) }
    waitForIdle()
}

internal fun layoutOf(shown: SemanticsNode): TextLayoutResult = mutableListOf<TextLayoutResult>()
    .also { shown.config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.single()

/** The texts on the screen with a line that ends inside a word. */
internal fun ComposeTestRule.brokenWords(): List<String> =
    onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult), useUnmergedTree = true)
        .fetchSemanticsNodes().map(::layoutOf).flatMap { layout ->
            val text = layout.layoutInput.text.text
            (0 until layout.lineCount - 1).map { layout.getLineEnd(it) }
                .filter { !text[it - 1].isWhitespace() && text[it - 1] != '-' }
                .map { text.substring(0, it) + "/" + text.substring(it) }
        }

/** For a window with a text field, which never comes to rest under Robolectric. */
internal fun ComposeTestRule.passFrames() = repeat(5) {
    mainClock.advanceTimeByFrame()
    shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
}

/** What is on the screen, without waiting for it to come to rest. */
internal fun nodesNow(): List<SemanticsNode> {
    fun roots(view: View): List<ViewRootForTest> = when (view) {
        is ViewRootForTest -> listOf(view)
        is ViewGroup -> view.children.toList().flatMap(::roots)
        else -> emptyList()
    }
    return WindowInspector.getGlobalWindowViews().flatMap(::roots)
        .flatMap { it.semanticsOwner.getAllSemanticsNodes(mergingEnabled = true) }
}

internal fun pressInDialog(word: String) {
    nodesNow().first { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == word } == true }
        .config[SemanticsActions.OnClick].action!!.invoke()
}

/** The download button of an album, whatever it says. The artist and the songs beside it take a press too. */
internal fun ComposeTestRule.albumButton(): SemanticsNodeInteraction {
    val options = RuntimeEnvironment.getApplication().getString(R.string.search_download_options)
    val isButton = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button)
    return onNode(isButton and hasAnySibling(isButton and hasText(options)))
}

/** A popup and its sheet have separate Compose roots. Compare their window positions in pixels. */
internal fun ComposeTestRule.assertNoticeAbove(target: SemanticsNodeInteraction, isError: Boolean = false) {
    val targetTop = target.fetchSemanticsNode().boundsInWindow.top
    runOnIdle {
        val popup = WindowInspector.getGlobalWindowViews().last()
        val params = popup.layoutParams as LayoutParams
        assertEquals(LayoutParams.TYPE_APPLICATION_SUB_PANEL, params.type)
        assertEquals(!isError, params.flags and LayoutParams.FLAG_NOT_TOUCHABLE != 0)
        val bottom = params.y + popup.height
        assertTrue("Popup ends at $bottom, target starts at $targetTop", popup.height > 0 && bottom <= targetTop)
    }
}

/** Turns the phone and shows [content] again, the way Android starts an activity anew. */
internal fun AndroidComposeTestRule<ActivityScenarioRule<ComponentActivity>, ComponentActivity>.turnPhone(
    content: @Composable () -> Unit,
) {
    val now = RuntimeEnvironment.getApplication().resources.configuration
    val (width, height) = now.screenHeightDp to now.screenWidthDp
    val scale = now.fontScale
    RuntimeEnvironment.setQualifiers("+w${width}dp-h${height}dp-${if (width > height) "land" else "port"}")
    RuntimeEnvironment.setFontScale(scale)
    val before = activity
    activityRule.scenario.recreate()
    activityRule.scenario.onActivity { it.setContent(content = content) }
    focusSheet()
    assertNotSame(before, activity)
    assertEquals(width, activity.resources.configuration.screenWidthDp)
    assertEquals(scale, activity.resources.configuration.fontScale)
}

/** What is on the screen, with every window where Android puts it. Robolectric gives all of them the origin. */
internal fun ComposeTestRule.drawScreen(): Bitmap {
    waitForIdle()
    return runOnIdle {
        val views = WindowInspector.getGlobalWindowViews()
        val screen = views.maxBy { it.height }
        val bitmap = Bitmap.createBitmap(screen.width, screen.height, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        for (view in views) {
            val params = view.layoutParams as LayoutParams
            val isDialog = params.type == LayoutParams.TYPE_APPLICATION && view.height < screen.height
            if (isDialog) canvas.drawColor(0x99000000.toInt())
            canvas.save()
            if (isDialog) {
                canvas.translate((screen.width - view.width) / 2f, (screen.height - view.height) / 2f)
            } else {
                canvas.translate(params.x.toFloat(), params.y.toFloat())
            }
            view.draw(canvas)
            canvas.restore()
        }
        bitmap
    }
}

/** Saves [drawScreen] as android-[name].png when SOULBEET_SCREENSHOT_DIR is set. */
internal fun ComposeTestRule.saveScreen(name: String) {
    val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
    val bitmap = drawScreen()
    File(dir).mkdirs()
    File(dir, "android-$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
}

/** What is drawn at the place of [node]. */
internal fun ComposeTestRule.draw(node: SemanticsNodeInteraction): Bitmap = node.fetchSemanticsNode().boundsInRoot.run {
    Bitmap.createBitmap(drawScreen(), left.roundToInt(), top.roundToInt(), width.roundToInt(), height.roundToInt())
}

internal fun SemanticsNodeInteraction.layout(): TextLayoutResult {
    val results = mutableListOf<TextLayoutResult>()
    performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(results) }
    return results.single()
}

/** The last letters of [words] are as far from the lower edge of their card as the first are from its side. */
internal fun ComposeTestRule.assertSameRoomBelowAsBeside(words: SemanticsNodeInteraction) {
    val text = words.layout()
    val last = text.lineCount - 1
    val at = words.fetchSemanticsNode().positionInWindow
    val screen = drawScreen()
    val (left, right) = at.x.toInt() to (at.x + text.getLineRight(last)).toInt()
    val (top, bottom) = (at.y + text.getLineTop(last)).toInt() to (at.y + text.getLineBottom(last)).toInt()
    val card = screen.getPixel(left - 8, top)
    val side = (left - 1 downTo 0).first { screen.getPixel(it, top) != card }
    val edge = (bottom until screen.height).first { screen.getPixel(left, it) != card }
    val letters = (bottom - 1 downTo top).first { y -> (left..right).any { screen.getPixel(it, y) != card } }
    val (beside, below) = (left - side - 1) / density.density to (edge - letters - 1) / density.density
    assertEquals("Room below, and beside", beside, below, 2f)
}
