package org.soulbeet.app.tv

import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.theme.SoulbeetTheme

@OptIn(ExperimentalTestApi::class, ExperimentalComposeUiApi::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w960dp-h540dp-land-xhdpi")
class TvDeviceTest {
    @get:Rule val compose = createComposeRule()

    private val home = mutableStateOf(true)
    private var disconnects = 0

    private fun showHeader(name: String = "Living room") {
        // The dialog opens in a new window and does not inherit the activity’s keyboard mode.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        compose.setContent {
            val input = LocalInputModeManager.current
            val content = remember { FocusRequester() }
            LaunchedEffect(Unit) {
                input.requestInputMode(InputMode.Keyboard)
                withFrameNanos { }
                content.requestFocus()
            }
            SoulbeetTheme {
                Column {
                    TvDevice(name, if (home.value) ({ disconnects += 1 }) else null)
                    TvAction("Playlist", {}, Modifier.focusRequester(content))
                }
            }
        }
    }

    private fun press(label: String, key: Key) {
        compose.onNodeWithText(label).assertIsDisplayed().assertIsFocused().performKeyInput { pressKey(key) }
    }

    @Test
    fun onlyHomeOffersSignOutAndLeavingHomeClosesAnOpenPrompt() {
        showHeader()
        press("Playlist", Key.DirectionUp)
        press("Disconnect from server", Key.DirectionCenter)
        compose.onNodeWithText("Cancel").assertIsFocused()
        compose.runOnIdle { home.value = false }
        compose.onNodeWithText("Disconnect from server?").assertDoesNotExist()
        compose.onNodeWithText("Living room").assertHasNoClickAction()
        compose.runOnIdle { home.value = true }
        compose.onNodeWithText("Disconnect from server?").assertDoesNotExist()
        assertEquals(0, disconnects)
    }

    @Test
    fun doubleOkCancelsAndOnlyExplicitConfirmationDisconnects() {
        val longName = "Living room ".repeat(20)
        showHeader(longName)
        val before = compose.onNodeWithText(longName).getUnclippedBoundsInRoot()
        assertTrue(before.width <= 280.dp)
        press("Playlist", Key.DirectionUp)
        assertEquals(before.height, compose.onNodeWithText("Disconnect from server").getUnclippedBoundsInRoot().height)
        press("Disconnect from server", Key.DirectionCenter)
        compose.onNodeWithText("Disconnect from server?").assertIsDisplayed()
        compose.onNodeWithText("Disconnecting removes your sign-in details", substring = true).assertIsDisplayed()
        press("Cancel", Key.DirectionCenter)
        compose.onNodeWithText("Disconnect from server?").assertDoesNotExist()
        assertEquals(0, disconnects)

        press("Disconnect from server", Key.DirectionCenter)
        press("Cancel", Key.DirectionRight)
        press("Disconnect", Key.DirectionCenter)
        compose.onNodeWithText("Disconnect from server?").assertDoesNotExist()
        assertEquals(1, disconnects)
    }
}
