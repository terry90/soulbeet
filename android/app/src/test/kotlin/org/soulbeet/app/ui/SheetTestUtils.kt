package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.WindowManager.LayoutParams
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.hasAnySibling
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.test.ext.junit.rules.ActivityScenarioRule
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertTrue
import org.robolectric.RuntimeEnvironment
import org.soulbeet.app.R

/** Robolectric creates the dialog without the focus event Android sends to the foreground window. */
internal fun ComposeTestRule.focusSheet() {
    runOnIdle { WindowInspector.getGlobalWindowViews().last().dispatchWindowFocusChanged(true) }
    waitForIdle()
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

/** Saves what is on the screen when SOULBEET_SCREENSHOT_DIR is set. Robolectric gives every window the origin. */
internal fun ComposeTestRule.saveScreen(name: String) {
    val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
    waitForIdle()
    runOnIdle {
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
        File(dir).mkdirs()
        File(dir, "android-$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
