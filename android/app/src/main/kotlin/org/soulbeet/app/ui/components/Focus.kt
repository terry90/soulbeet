package org.soulbeet.app.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalInputModeManager

/**
 * Moves the focus to the target. While it is not laid out (a row a lazy list has scrolled past, a
 * branch that is not shown, a sheet that is still opening) this does nothing and answers false,
 * where [FocusRequester.requestFocus] ends the app.
 */
internal fun FocusRequester.requestFocusIfPresent(): Boolean =
    try {
        requestFocus()
        true
    } catch (e: IllegalStateException) {
        // Compose has no way to ask beforehand. Any other fault is a real one.
        if ("FocusRequester is not initialized" !in e.message.orEmpty()) throw e
        false
    }

/**
 * For a press whose answer moves the focus. A button takes none from a finger, so what had it before
 * would look like what the listener went to after the press. With keys the button itself has it.
 */
@Composable
internal fun letsGoOfFocus(): () -> Unit {
    val focus = LocalFocusManager.current
    val input = LocalInputModeManager.current
    return { if (input.inputMode == InputMode.Touch) focus.clearFocus() }
}
