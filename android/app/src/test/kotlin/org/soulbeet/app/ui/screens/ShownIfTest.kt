package org.soulbeet.app.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ShownIfTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun whatIsNotShownTakesNoPressBesideWhatIs() {
        var hidden = 0
        var shown = 0
        compose.setContent {
            Box(Modifier.testTag("place")) {
                Box(Modifier.shownIf(false).size(120.dp, 48.dp).clickable { hidden++ })
                Box(Modifier.shownIf(true).size(60.dp, 48.dp).clickable { shown++ })
            }
        }
        compose.onNodeWithTag("place").performTouchInput { click(Offset(width * 0.8f, centerY)) }
        compose.onNodeWithTag("place").performTouchInput { click(Offset(width * 0.2f, centerY)) }
        compose.runOnIdle { assertEquals(listOf(0, 1), listOf(hidden, shown)) }
    }
}
