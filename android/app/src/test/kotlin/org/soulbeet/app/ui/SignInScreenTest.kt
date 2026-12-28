package org.soulbeet.app.ui

import android.content.Context
import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.R
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.data.FailedSignIn
import org.soulbeet.app.data.NativeOidcUiState
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SignInPlace
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.media.LocalizedContext
import org.soulbeet.app.ui.screens.OnboardingScreen
import org.soulbeet.app.ui.screens.QrScannerSheet
import org.soulbeet.app.ui.screens.ViewfinderCover
import org.soulbeet.app.ui.screens.cameraRests

private const val SERVER = "https://music.example.com"

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class SignInScreenTest {
    @get:Rule val compose = createComposeRule()

    private var language by mutableStateOf("en")
    private var width by mutableIntStateOf(390)
    private var textSize by mutableFloatStateOf(1f)
    private var connecting by mutableStateOf<SignInPlace?>(null)
    private var failed by mutableStateOf<FailedSignIn?>(null)
    private var oidc by mutableStateOf(NativeOidcUiState())
    private val passwords = mutableListOf<Triple<String, String, String>>()
    private val retries = mutableListOf<String>()

    private fun words(id: Int, vararg args: Any): String = LocalizedContext
        .wrap(ApplicationProvider.getApplicationContext<Context>(), language)
        .getString(id, *args)

    private lateinit var back: OnBackPressedDispatcher
    private var cancellations = 0
    private var scanner by mutableStateOf(DevicePairingUiState())

    private fun show(accountName: String? = null) = compose.setContent {
        back = LocalOnBackPressedDispatcherOwner.current!!.onBackPressedDispatcher
        val localized = LocalizedContext.wrap(LocalContext.current, language)
        CompositionLocalProvider(
            LocalActivityResultRegistryOwner provides checkNotNull(LocalActivityResultRegistryOwner.current),
            LocalContext provides localized,
            LocalConfiguration provides localized.resources.configuration,
            LocalDensity provides Density(LocalDensity.current.density, textSize),
        ) {
            SoulbeetTheme {
                key(language, width, textSize) {
                    Box(Modifier.width(width.dp)) {
                        OnboardingScreen(
                            initialServerUrl = SERVER,
                            accountName = accountName,
                            onCancel = { cancellations++ },
                            pairingState = scanner,
                            onOpenQrScanner = { scanner = DevicePairingUiState(isSheetOpen = true) },
                            onDismissQrScanner = { scanner = DevicePairingUiState() },
                            onAddressEdited = { failed = null },
                            connecting = connecting,
                            failed = failed,
                            oidcState = oidc,
                            onRetryOptions = { retries += it },
                            onConnectPassword = { server, name, password -> passwords += Triple(server, name, password) },
                            onConnectToken = { _, _, _ -> },
                        )
                    }
                }
            }
        }
    }

    private fun unfold() {
        compose.onNodeWithText(words(R.string.android_onboarding_signin_password)).performScrollTo().performClick()
        compose.onNodeWithText(words(R.string.android_onboarding_use_key)).performScrollTo().performClick()
        compose.waitForIdle()
    }

    /** Also one that takes no text while a sign-in runs. */
    private val isField = SemanticsMatcher.keyIsDefined(SemanticsProperties.EditableText)

    private fun field(id: Int) = compose.onNode(hasText(words(id)) and isField)

    private fun button(vararg ids: Int): SemanticsNodeInteraction {
        val any = ids.map { hasText(words(it)) }.reduce { a, b -> a or b }
        return compose.onNode(any and hasClickAction() and !isField)
    }

    private fun typed(field: SemanticsNodeInteraction): String =
        field.fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)?.text.orEmpty()

    @Test
    fun signingBackInKeepsTheSameAccountAndCanBeCancelledWhenIdle() {
        show(accountName = "mara")
        compose.onNodeWithText(words(R.string.errors_session_expired)).assertIsDisplayed()
        compose.onNodeWithText(words(R.string.android_onboarding_welcome)).assertDoesNotExist()
        compose.saveScreen("sign-in-again")
        for ((id, value) in listOf(
            R.string.android_onboarding_server_address to SERVER,
            R.string.android_onboarding_username to "mara",
        )) {
            assertEquals(value, typed(field(id)))
            assertFalse(field(id).fetchSemanticsNode().config[SemanticsProperties.IsEditable])
        }
        field(R.string.android_onboarding_password).performScrollTo().performTextInput("new password")
        button(R.string.android_onboarding_sign_in).performScrollTo().performClick()
        assertEquals(listOf(Triple(SERVER, "mara", "new password")), passwords)
        val cancel = compose.onNodeWithContentDescription(words(R.string.android_common_cancel))
        connecting = SignInPlace.PASSWORD
        cancel.assertIsNotEnabled()
        compose.runOnIdle { back.onBackPressed() }
        assertEquals(0, cancellations)
        connecting = null
        cancel.performScrollTo().performClick()
        assertEquals(1, cancellations)
    }

    @Test
    fun theBackButtonLeavesThePairingCodeBeforeLeavingSignIn() {
        show(accountName = "mara")
        button(R.string.android_onboarding_enter_code).performScrollTo().performClick()
        val address = field(R.string.android_qr_server_label)
        assertEquals(SERVER, typed(address))
        assertFalse(address.fetchSemanticsNode().config[SemanticsProperties.IsEditable])
        compose.runOnIdle { back.onBackPressed() }
        address.assertDoesNotExist()
        assertEquals(0, cancellations)
        compose.runOnIdle { back.onBackPressed() }
        assertEquals(1, cancellations)
    }

    @Test
    fun aRefusedPasswordIsEmptiedAndNothingElse() {
        show()
        unfold()
        field(R.string.android_onboarding_username).performScrollTo().performTextInput("mara")
        field(R.string.android_onboarding_password).performScrollTo().performTextInput("not the one")
        button(R.string.android_onboarding_sign_in).performScrollTo().performClick()
        assertEquals(listOf(Triple(SERVER, "mara", "not the one")), passwords)

        connecting = SignInPlace.PASSWORD
        button(R.string.auth_signing_in).performScrollTo().performClick()
        assertEquals("one press, one request", 1, passwords.size)

        for ((attempt, failure) in listOf(SignInFailure.Credentials, SignInFailure.Credentials, SignInFailure.Refused).withIndex()) {
            connecting = null
            failed = FailedSignIn(SignInPlace.PASSWORD, failure, attempt + 1)
            compose.waitForIdle()
            val password = field(R.string.android_onboarding_password).assertIsFocused()
            assertEquals("", typed(password))
            assertEquals("mara", typed(field(R.string.android_onboarding_username)))
            val text = if (failure == SignInFailure.Credentials) R.string.errors_invalid_credentials else R.string.auth_refused
            val again = button(R.string.auth_try_again)
            assertStandsAbove(again, text)

            // The empty field is asked for, not the server.
            again.performClick()
            assertEquals(1, passwords.size)
            password.assertIsFocused().performTextInput("another")
        }
        button(R.string.auth_try_again).performClick()
        assertEquals(Triple(SERVER, "mara", "another"), passwords.last())
    }

    @Test
    fun aPasswordNobodyJudgedStaysForTheNextTry() {
        show()
        unfold()
        field(R.string.android_onboarding_password).performScrollTo().performTextInput("the right one")
        val username = field(R.string.android_onboarding_username)
        username.performScrollTo().performTextInput("mara")
        for (attempt in 1..2) {
            failed = FailedSignIn(SignInPlace.PASSWORD, SignInFailure.Unavailable, attempt)
            compose.waitForIdle()
            username.assertIsFocused()
            val again = button(R.string.auth_try_again).performScrollTo()
            assertStandsAbove(again, R.string.auth_unavailable)
            again.performClick()
            assertEquals(List(attempt) { Triple(SERVER, "mara", "the right one") }, passwords)
        }
    }

    @Test
    fun whenNoServerWasReachedThePasswordStaysAndTheAddressIsAskedFor() {
        show()
        unfold()
        field(R.string.android_onboarding_username).performScrollTo().performTextInput("mara")
        field(R.string.android_onboarding_password).performScrollTo().performTextInput("the right one")
        for ((attempt, failure) in listOf(SignInFailure.NoAnswer, SignInFailure.Address, SignInFailure.NoAnswer).withIndex()) {
            failed = FailedSignIn(SignInPlace.PASSWORD, failure, attempt + 1)
            field(R.string.android_onboarding_server_address).assertIsFocused()
            assertEquals("the right one".length, typed(field(R.string.android_onboarding_password)).length)
            field(R.string.android_onboarding_username).performScrollTo().performClick()
        }
    }

    @Test
    fun aFailureIsForgottenOnceItsAddressIsAnother() {
        show()
        unfold()
        failed = FailedSignIn(SignInPlace.PASSWORD, SignInFailure.NoAnswer, 1)
        compose.onNodeWithText(words(R.string.auth_no_answer)).assertExists()
        field(R.string.android_onboarding_server_address).performScrollTo().performTextReplacement("https://other.example.com")
        compose.onAllNodesWithText(words(R.string.auth_no_answer)).assertCountEquals(0)
        compose.onAllNodesWithText(words(R.string.auth_try_again)).assertCountEquals(0)
    }

    @Test
    fun noFieldChangesWhileASignInRuns() {
        show()
        unfold()
        val fields = listOf(
            R.string.android_onboarding_server_address,
            R.string.android_onboarding_username,
            R.string.android_onboarding_password,
            R.string.android_onboarding_access_key,
        )
        fun editable(id: Int) = field(id).fetchSemanticsNode().config[SemanticsProperties.IsEditable]
        assertEquals(List(4) { true }, fields.map(::editable))
        for (place in SignInPlace.entries) {
            connecting = place
            compose.waitForIdle()
            assertEquals("$place", List(4) { false }, fields.map(::editable))
        }
        // Nor does the field for the key become one for a session cookie.
        compose.onNodeWithText(words(R.string.android_onboarding_session_cookie)).performScrollTo().performClick()
        field(R.string.android_onboarding_access_key)
        connecting = null
        compose.waitForIdle()
        assertEquals(List(4) { true }, fields.map(::editable))
    }

    @Test
    fun aScreenReaderHearsThatASignInRunsAndHowItEnded() {
        fun speaks(node: SemanticsNodeInteraction) =
            node.fetchSemanticsNode().config.getOrNull(SemanticsProperties.LiveRegion) == LiveRegionMode.Polite
        show()
        unfold()
        val buttons = mapOf(
            SignInPlace.BROWSER to R.string.android_onboarding_finishing_signin,
            SignInPlace.PASSWORD to R.string.auth_signing_in,
            SignInPlace.KEY to R.string.auth_signing_in,
        )
        for ((place, label) in buttons) {
            connecting = place
            compose.waitForIdle()
            assertTrue("$place", speaks(button(label)))
            // The places are there before a message comes, so that its coming is a change.
            val silent = hasNoText and SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite)
            val before = compose.onAllNodes(silent).fetchSemanticsNodes().map { it.id }
            connecting = null
            failed = FailedSignIn(place, SignInFailure.Refused, 1)
            val told = compose.onNodeWithText(words(R.string.auth_refused))
            assertTrue("$place", speaks(told))
            assertTrue("$place", place == SignInPlace.BROWSER || told.fetchSemanticsNode().id in before)
            assertTrue("$place", !speaks(button(R.string.auth_try_again)))
            failed = null
        }
        oidc = NativeOidcUiState(probedServerUrl = SERVER, optionsFailed = true)
        assertTrue(speaks(compose.onNodeWithText(words(R.string.auth_options_failed))))
        // At rest there is nothing to announce.
        assertTrue(!speaks(compose.onNodeWithText(words(R.string.android_onboarding_browser_hint))))
    }

    @Test
    fun aFailureStandsAtThePressedButtonOnly() {
        show()
        unfold()
        val refused = R.string.auth_refused
        for ((place, itsButton) in listOf(
            SignInPlace.BROWSER to R.string.android_onboarding_signin_browser,
            SignInPlace.PASSWORD to R.string.android_onboarding_sign_in,
            SignInPlace.KEY to R.string.android_onboarding_connect_with_key,
        )) {
            failed = null
            compose.waitForIdle()
            val before = button(itsButton).getUnclippedBoundsInRoot()
            failed = FailedSignIn(place, SignInFailure.Refused, 1)
            compose.waitForIdle()
            compose.onAllNodesWithText(words(refused)).assertCountEquals(1)
            assertEquals("$place", before, button(R.string.auth_try_again).getUnclippedBoundsInRoot())
        }
    }

    @Test
    fun retryOptionsAsksForTheOptionsAndNothingElse() {
        show()
        oidc = NativeOidcUiState(probedServerUrl = SERVER, optionsFailed = true)
        compose.onNodeWithText(words(R.string.auth_options_failed)).performScrollTo()
        button(R.string.auth_retry_options).performClick()
        oidc = oidc.copy(isProbingOptions = true)
        button(R.string.auth_retry_options).performClick()
        assertEquals(listOf(SERVER), retries)
        assertTrue(passwords.isEmpty())
        // What one server said is not shown under the address of another.
        field(R.string.android_onboarding_server_address).performScrollTo().performTextReplacement("https://other.example.com")
        compose.onAllNodesWithText(words(R.string.auth_retry_options)).assertCountEquals(0)
        field(R.string.android_onboarding_server_address).performTextReplacement("")
        button(R.string.android_onboarding_signin_browser).assertIsNotEnabled()
    }

    @Test
    fun nothingMovesBetweenTheStatesOfASignIn() {
        show()
        val options = NativeOidcUiState(probedServerUrl = SERVER)
        fun failure(place: SignInPlace, failure: SignInFailure) {
            failed = FailedSignIn(place, failure, 1)
        }
        val states = listOf<Pair<String, () -> Unit>>(
            "waiting for the browser" to { oidc = options.copy(isAwaitingBrowser = true) },
            "finishing" to { oidc = options.copy(isExchanging = true) },
            "browser denied" to { failure(SignInPlace.BROWSER, SignInFailure.SsoDenied) },
            "browser stopped" to { failure(SignInPlace.BROWSER, SignInFailure.BrowserStopped) },
            "account not linked" to { failure(SignInPlace.BROWSER, SignInFailure.SsoLinkFirst) },
            "default password after the browser" to { failure(SignInPlace.BROWSER, SignInFailure.DefaultPassword) },
            "single sign-on off" to { failure(SignInPlace.BROWSER, SignInFailure.SsoDisabled) },
            "signing in" to { connecting = SignInPlace.PASSWORD },
            "wrong password" to { failure(SignInPlace.PASSWORD, SignInFailure.Credentials) },
            "server problem" to { failure(SignInPlace.PASSWORD, SignInFailure.Unavailable) },
            "wait" to { failure(SignInPlace.PASSWORD, SignInFailure.Wait(30)) },
            "default password" to { failure(SignInPlace.PASSWORD, SignInFailure.DefaultPassword) },
            "key working" to { connecting = SignInPlace.KEY },
            "key refused" to { failure(SignInPlace.KEY, SignInFailure.Key) },
            "options loading" to { oidc = options.copy(isProbingOptions = true) },
            "options failed" to { oidc = options.copy(optionsFailed = true) },
            "options loading again" to { oidc = options.copy(optionsFailed = true, isProbingOptions = true) },
            "options loaded" to { oidc = options },
        )
        for (tag in listOf("en", "de", "fr", "es", "ru")) for ((dp, size) in listOf(320 to 1f, 390 to 1f, 320 to 1.3f, 390 to 2f)) {
            language = tag
            width = dp
            textSize = size
            compose.waitForIdle()
            unfold()
            val rest = places()
            for ((name, enter) in states) {
                enter()
                compose.waitForIdle()
                assertEquals("$tag $dp x$size $name", rest, places())
                connecting = null
                failed = null
                oidc = NativeOidcUiState()
            }
        }
    }

    /** A message takes two lines at 390 dp and three at 320, and no label needs a second line. */
    @Test
    fun noPlaceIsHigherThanItsMessagesNeed() {
        show()
        for (tag in listOf("en", "de", "fr", "es")) for ((dp, room) in listOf(390 to 52.dp, 320 to 70.dp)) {
            language = tag
            width = dp
            compose.waitForIdle()
            unfold()
            for ((above, below) in listOf(
                R.string.android_onboarding_server_address to R.string.android_onboarding_signin_browser,
                R.string.android_onboarding_password to R.string.android_onboarding_sign_in,
                R.string.android_onboarding_access_key to R.string.android_onboarding_connect_with_key,
            )) {
                val button = button(below).getUnclippedBoundsInRoot()
                val name = "$tag $dp ${words(below)}"
                assertNear(room + 16.dp, button.top - field(above).getUnclippedBoundsInRoot().bottom, name)
                assertNear(52.dp, button.bottom - button.top, name)
            }
        }
    }

    private fun places(): Map<String, DpRect> {
        compose.waitForIdle()
        compose.onNodeWithText(words(R.string.android_onboarding_hide_key)).performScrollTo()
        return mapOf(
            "address" to field(R.string.android_onboarding_server_address),
            "browser" to compose.onAllNodes(
                (hasText(words(R.string.android_onboarding_signin_browser)) or
                    hasText(words(R.string.android_onboarding_waiting_browser)) or
                    hasText(words(R.string.android_onboarding_finishing_signin)) or
                    hasText(words(R.string.auth_try_again))) and hasClickAction(),
            )[0],
            "fold" to compose.onNodeWithText(words(R.string.android_onboarding_signin_password)),
            "username" to field(R.string.android_onboarding_username),
            "password" to field(R.string.android_onboarding_password),
            "key fold" to compose.onNodeWithText(words(R.string.android_onboarding_hide_key)),
            "key" to field(R.string.android_onboarding_access_key),
        ).mapValues { it.value.getUnclippedBoundsInRoot() }
    }

    @Test
    fun theScanSheetTellsAFailureAboveItsButton() {
        val sent = mutableListOf<String>()
        showSheet { sent += it }
        val link = button(R.string.android_qr_link_device).assertIsNotEnabled().getUnclippedBoundsInRoot()
        field(R.string.android_qr_code_label).performTextInput("K7P4-M9X2")
        button(R.string.android_qr_link_device).performClick()
        pairing = pairing.copy(isRedeeming = true)
        val working = button(R.string.android_qr_connecting)
        assertEquals(link, working.getUnclippedBoundsInRoot())
        working.performClick()
        for (id in listOf(R.string.android_qr_server_label, R.string.android_qr_code_label)) {
            assertEquals(false, field(id).fetchSemanticsNode().config[SemanticsProperties.IsEditable])
        }
        assertEquals(listOf("K7P4-M9X2"), sent)

        // After a problem the same code can be sent again.
        pairing = DevicePairingUiState(isSheetOpen = true, failure = SignInFailure.Unavailable)
        assertEquals(link, button(R.string.auth_try_again).getUnclippedBoundsInRoot())
        button(R.string.auth_try_again).performClick()
        assertEquals(List(2) { "K7P4-M9X2" }, sent)

        // A used one cannot, so another is asked for.
        pairing = DevicePairingUiState(isSheetOpen = true, failure = SignInFailure.CodeRefused)
        val again = button(R.string.auth_try_again)
        assertEquals(link, again.getUnclippedBoundsInRoot())
        assertStandsAbove(again, R.string.auth_code_refused)
        val code = field(R.string.android_qr_code_label).assertIsFocused()
        assertEquals("", typed(code))
        again.performClick()
        assertEquals(2, sent.size)
        code.assertIsFocused().performTextInput("A")
        assertNull("What was said about the old code is gone", pairing.failure)

        pairing = pairing.copy(failure = SignInFailure.NoAnswer)
        field(R.string.android_qr_server_label).assertIsFocused().performTextReplacement("https://other.example.com")
        assertNull(pairing.failure)
        assertEquals("A", typed(code))

        // A code that went through is used up as well, also when the library did not open then.
        pairing = pairing.copy(failure = SignInFailure.Unavailable, codeSpent = true)
        assertEquals("", typed(code.assertIsFocused()))
        code.performTextInput("B")
        assertEquals("B", typed(code))

        // Nor does it follow the listener to the camera.
        pairing = pairing.copy(failure = SignInFailure.Unavailable)
        compose.onNodeWithText(words(R.string.android_qr_tab_scan)).performClick()
        compose.waitForIdle()
        assertNull(pairing.failure)
    }

    @Test
    fun theCameraRestsWhileAFailureIsReadAndGoesOnWhenAsked() {
        val open = DevicePairingUiState(isSheetOpen = true)
        assertFalse(open.cameraRests)
        // Something else than a pairing code came into view: the search goes on.
        assertFalse(open.copy(failure = SignInFailure.CodeUnreadable).cameraRests)
        for (failure in listOf(SignInFailure.CodeRefused, SignInFailure.Unavailable, SignInFailure.Wait(30))) {
            assertTrue("$failure", open.copy(failure = failure).cameraRests)
        }
        pairing = open.copy(failure = SignInFailure.Unavailable)
        compose.setContent { SoulbeetTheme { ViewfinderCover(pairing, onGoOn = { pairing = open }) } }
        button(R.string.auth_try_again).performClick()
        assertFalse(pairing.cameraRests)
        compose.onAllNodesWithText(words(R.string.auth_try_again)).assertCountEquals(0)
    }

    private var pairing by mutableStateOf(DevicePairingUiState(isSheetOpen = true))

    private fun showSheet(onSend: (String) -> Unit) {
        compose.setContent {
            SoulbeetTheme {
                QrScannerSheet(
                    pairingState = pairing,
                    initialServerUrl = SERVER,
                    startInManualMode = true,
                    onDismiss = {},
                    onQrScanned = {},
                    onSubmitManualCode = { _, code -> onSend(code) },
                    onConfirmCleartextQr = {},
                    onDismissCleartextQr = {},
                    onEdited = { pairing = pairing.copy(failure = null) },
                )
            }
        }
    }

    /** The message ends 8 above its button, and its words 8 above that. */
    private fun assertStandsAbove(button: SemanticsNodeInteraction, message: Int) {
        val top = button.getUnclippedBoundsInRoot().top
        val place = compose.onNodeWithText(words(message))
        assertNear(8.dp, top - place.getUnclippedBoundsInRoot().bottom)
        val id = place.fetchSemanticsNode().id
        val told = compose.onNode(
            hasText(words(message)) and hasAnyAncestor(SemanticsMatcher("is in the place") { it.id == id }),
            useUnmergedTree = true,
        )
        assertNear(16.dp, top - told.getUnclippedBoundsInRoot().bottom)
    }

    private val hasNoText = SemanticsMatcher.keyNotDefined(SemanticsProperties.Text)

    private fun assertNear(expected: Dp, actual: Dp, name: String = "") = assertEquals(name, expected.value, actual.value, 1f)
}
