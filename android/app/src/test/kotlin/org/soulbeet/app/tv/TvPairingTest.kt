package org.soulbeet.app.tv

import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsActions
import androidx.activity.ComponentActivity
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.pressKey
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.R
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.saveScreen

@OptIn(ExperimentalTestApi::class, ExperimentalComposeUiApi::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w960dp-h540dp-land-xhdpi")
class TvPairingTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun supportsSelfHostedAddressesWithoutAcceptingSecretsOrInvalidSchemes() {
        assertEquals("https://music.example.com/beets", tvServerAddress(" music.example.com/beets/ "))
        assertEquals("http://[::1]:9765", tvServerAddress("http://[::1]:9765/"))
        assertEquals("https://music.lan:9765", tvServerAddress("music.lan:9765///"))
        for (invalid in listOf(" ", "/", " /// ", "/path", "https://", "https:///path", "https:/path", "music.lan:65536")) {
            assertNull(invalid, tvServerAddress(invalid))
        }
        assertNull(tvServerAddress("bad host"))
        assertNull(tvServerAddress("ftp://music.example.com"))
        assertNull(tvServerAddress("https://name:password@music.example.com"))
        assertNull(tvServerAddress("https://music.example.com/?auth=private"))
    }

    private fun key(key: Key) = compose.onRoot().performKeyInput { pressKey(key) }

    private val busy = mutableStateOf(false)
    private val failure = mutableStateOf<SignInFailure?>(null)
    private val codeSpent = mutableStateOf(false)
    private val attempts = mutableListOf<Pair<String, String>>()
    private val server get() = compose.onNodeWithContentDescription(compose.activity.getString(R.string.android_qr_server_label))

    private fun showPairing(recovery: TvRecovery? = null) {
        compose.setContent {
            val input = LocalInputModeManager.current
            LaunchedEffect(Unit) { input.requestInputMode(InputMode.Keyboard) }
            SoulbeetTheme {
                TvPairingContent(
                    busy = busy.value,
                    failure = failure.value,
                    codeSpent = codeSpent.value,
                    recovery = recovery,
                    onEdited = {
                        failure.value = null
                        codeSpent.value = false
                    },
                    onLink = { address, code -> attempts.add(address to code) },
                )
            }
        }
    }

    /** The app takes a code up a moment after the press. */
    private fun takenUp() = compose.runOnIdle {
        codeSpent.value = false
        failure.value = null
        busy.value = true
    }

    private fun fails(why: SignInFailure, spent: Boolean = false) = compose.runOnIdle {
        codeSpent.value = spent
        failure.value = why
        busy.value = false
    }

    private fun type(code: String) = code.forEach { compose.onNodeWithText(it.toString()).performClick() }

    @Test
    fun signingBackInUsesTheSavedServerAndBackCancelsOnlyWhenIdle() {
        var cancelled = 0
        val address = "https://music.example.com/base"
        showPairing(TvRecovery(address, "mara") { cancelled++ })
        server.assertDoesNotExist()
        compose.onNodeWithText("mara", substring = true).assertIsDisplayed()
        compose.onNodeWithText(address, substring = true).assertIsDisplayed()
        compose.onNodeWithText("0").assertIsFocused()
        compose.saveScreen("tv-sign-in-code")
        type("K7P4M9X2")
        key(Key.DirectionCenter)
        assertEquals(listOf(address to "K7P4M9X2"), attempts)
        takenUp()
        compose.runOnIdle { compose.activity.onBackPressedDispatcher.onBackPressed() }
        assertEquals(0, cancelled)
        fails(SignInFailure.CodeRefused, spent = true)
        compose.onNodeWithText("0").assertIsFocused()
        compose.onNodeWithText("Link TV").assertIsNotEnabled()
        compose.runOnIdle { compose.activity.onBackPressedDispatcher.onBackPressed() }
        assertEquals(1, cancelled)
        server.assertDoesNotExist()
    }

    @Test
    fun slashOnlyAddressKeepsFocusForCorrectionBeforePairing() {
        showPairing()
        server.performTextInput("///")
        key(Key.DirectionDown)
        key(Key.DirectionCenter)
        compose.onNodeWithText(compose.activity.getString(R.string.android_tv_invalid_address)).assertIsDisplayed()
        server.assertIsFocused().performTextReplacement("music.lan:9765")
        server.performImeAction()
        compose.onNodeWithText("0").assertIsFocused()
    }

    @Test
    fun remoteCanRetryARejectedCodeWithoutRetypingTheServer() {
        showPairing()
        server.performTextInput("music.example.com/base")
        key(Key.DirectionDown)
        compose.onNodeWithText("Continue").assertIsFocused()
        key(Key.DirectionCenter)
        compose.onNodeWithText("0").assertIsFocused()
        key(Key.DirectionRight)
        key(Key.DirectionDown)
        compose.onNodeWithText("9").assertIsFocused()
        val link = compose.onNodeWithText("Link TV")
        repeat(7) { key(Key.DirectionCenter) }
        link.assertIsNotEnabled()
        key(Key.DirectionCenter)
        link.assertIsFocused()
        compose.onNodeWithContentDescription("Delete last character").performClick()
        link.assertIsNotEnabled()
        key(Key.DirectionCenter)
        link.assertIsFocused()
        key(Key.DirectionCenter)
        takenUp()
        compose.onNodeWithText("Loading...").assertIsDisplayed()
        val url = "https://music.example.com/base"
        compose.runOnIdle { assertEquals(listOf(url to "99999990"), attempts) }
        fails(SignInFailure.CodeRefused)
        compose.onNodeWithText(compose.activity.getString(R.string.auth_code_refused)).assertIsDisplayed()
        compose.onNodeWithText("0").assertIsFocused()
        link.assertIsNotEnabled()
        type("K7P4M9X2")
        link.performClick()
        compose.runOnIdle { assertEquals(listOf(url to "99999990", url to "K7P4M9X2"), attempts) }
    }

    @Test
    fun deletingFromAFullCodeLeavesTheFocusOnTheDeleteKey() {
        showPairing()
        server.performTextInput("music.example.com")
        server.performImeAction()
        type("23456789")
        val erase = compose.onNodeWithContentDescription("Delete last character")
        erase.performSemanticsAction(SemanticsActions.RequestFocus)
        key(Key.DirectionCenter)
        erase.assertIsFocused()
    }

    @Test
    fun aServerProblemKeepsTheCodeAndNothingMoves() {
        showPairing()
        server.performTextInput("music.example.com")
        server.performImeAction()
        type("K7P4M9X2")
        fun places() = listOf(
            compose.onNodeWithText(compose.activity.getString(R.string.android_tv_link_title)),
            compose.onNodeWithText("A"),
            compose.onNodeWithContentDescription("Delete last character"),
        ).map { it.getUnclippedBoundsInRoot() }
        val rest = places()
        compose.onNodeWithText("Link TV").performClick()
        takenUp()
        compose.onNodeWithText("Loading...").assertIsDisplayed()
        assertEquals(rest, places())
        // The remote may press on, but nothing changes while the TV asks.
        key(Key.DirectionCenter)
        compose.runOnIdle { assertEquals(1, attempts.size) }
        fails(SignInFailure.Unavailable)
        compose.onNodeWithText(compose.activity.getString(R.string.auth_unavailable)).assertIsDisplayed()
        assertEquals(rest, places())
        compose.onNodeWithText("Try again").assertIsFocused().performClick()
        compose.runOnIdle { assertEquals(List(2) { "https://music.example.com" to "K7P4M9X2" }, attempts) }
        takenUp()
        fails(SignInFailure.CodeRefused)
        compose.onNodeWithText(compose.activity.getString(R.string.auth_code_refused)).assertIsDisplayed()
        assertEquals(rest, places())
        compose.onNodeWithText("Link TV").assertIsNotEnabled()

        // One that went through is used up as well, also when the library did not open then.
        type("K7P4M9X2")
        compose.onNodeWithText("Link TV").performClick()
        takenUp()
        fails(SignInFailure.Unavailable, spent = true)
        compose.onNodeWithText(compose.activity.getString(R.string.auth_unavailable)).assertIsDisplayed()
        assertEquals(rest, places())
        compose.onNodeWithText("0").assertIsFocused()
        // The next code is typed as usual.
        type("K7P4M9X2")
        compose.onNodeWithText("Link TV").assertIsFocused().performClick()
        compose.runOnIdle { assertEquals(4, attempts.size) }
    }

    @Test
    fun theNextCodeStaysInItsFieldWhenItIsSent() {
        showPairing()
        server.performTextInput("music.example.com")
        server.performImeAction()
        val link = compose.onNodeWithText("Link TV")
        val sent = mutableListOf<Pair<String, String>>()
        for ((why, spent) in listOf(SignInFailure.CodeRefused to false, SignInFailure.Unavailable to true)) {
            type("K7P4M9X2")
            link.performClick()
            takenUp()
            fails(why, spent)

            type("T3WQ8N5A")
            link.performClick()
            // The press is not taken up yet, and what became of the first code says nothing about this one.
            link.assertIsEnabled()
            takenUp()
            fails(SignInFailure.NoAnswer)
            compose.onNodeWithText("Try again").assertIsFocused().performClick()
            sent += listOf("K7P4M9X2", "T3WQ8N5A", "T3WQ8N5A").map { "https://music.example.com" to it }
            compose.runOnIdle { assertEquals(sent, attempts) }
            takenUp()
            fails(SignInFailure.CodeRefused)
        }
    }

    @Test
    fun backFromCodeRestoresAddressAndDiscardsThePartialCode() {
        showPairing()
        server.performTextInput("music.example.com")
        server.performImeAction()
        compose.onNodeWithText("K").performClick()
        compose.runOnIdle { compose.activity.onBackPressedDispatcher.onBackPressed() }
        server.assertTextContains("https://music.example.com")
        server.performImeAction()
        type("7P4M9X2")
        compose.onNodeWithText("Link TV").assertIsNotEnabled()
    }

    @Test
    @Config(qualifiers = "de-w760dp-h440dp-land-mdpi")
    fun narrowTvAndLargeTextKeepFirstKeyAndLinkReachable() {
        RuntimeEnvironment.setFontScale(1.5f)
        showPairing()
        server.performTextInput("music.example.com")
        server.performImeAction()
        compose.onNodeWithText("0").assertIsFocused().assertIsDisplayed()
        repeat(8) { key(Key.DirectionCenter) }
        compose.onNodeWithText(compose.activity.getString(R.string.android_tv_link))
            .assertIsFocused().assertIsDisplayed()
    }
}
