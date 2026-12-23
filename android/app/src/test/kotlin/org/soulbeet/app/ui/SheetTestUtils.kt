package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.WindowManager.LayoutParams
import android.view.inspector.WindowInspector
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import java.io.File

/** Robolectric creates the dialog without the focus event Android sends to the foreground window. */
internal fun ComposeTestRule.focusSheet() {
    runOnIdle { WindowInspector.getGlobalWindowViews().last().dispatchWindowFocusChanged(true) }
    waitForIdle()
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
