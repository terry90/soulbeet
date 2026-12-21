package org.soulbeet.app.ui

import android.view.WindowManager.LayoutParams
import android.view.inspector.WindowInspector
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.junit4.ComposeTestRule
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue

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
