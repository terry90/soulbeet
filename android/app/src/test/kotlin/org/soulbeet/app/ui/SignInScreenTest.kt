package org.soulbeet.app.ui

import android.content.Context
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
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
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

    private fun show() = compose.setContent {
        val localized = LocalizedContext.wrap(LocalContext.current, language)
        CompositionLocalProvider(
            LocalContext provides localized,
            LocalConfiguration provides localized.resources.configuration,
            LocalDensity provides Density(LocalDensity.current.density, textSize),
        ) {
            SoulbeetTheme {
                key(language, width, textSize) {
                    Box(Modifier.width(width.dp)) {
                        OnboardingScreen(
                            initialServerUrl = SERVER,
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

    private fun field(id: Int) = compose.onNode(hasText(words(id)) and hasSetTextAction())

    private fun button(vararg ids: Int): SemanticsNodeInteraction {
        val any = ids.map { hasText(words(it)) }.reduce { a, b -> a or b }
        return compose.onNode(any and hasClickAction() and !hasSetTextAction())
    }

    private fun typed(field: SemanticsNodeInteraction): String =
        field.fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)?.text.orEmpty()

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

        for ((attempt, failure) in listOf(SignInFailure.Credentials, SignInFailure.Credentials, SignInFailure.Unavailable).withIndex()) {
            connecting = null
            failed = FailedSignIn(SignInPlace.PASSWORD, failure, attempt + 1)
            compose.waitForIdle()
            val password = field(R.string.android_onboarding_password).assertIsFocused()
            assertEquals("", typed(password))
            assertEquals("mara", typed(field(R.string.android_onboarding_username)))
            val text = if (failure == SignInFailure.Credentials) R.string.errors_invalid_credentials else R.string.auth_unavailable
            val message = compose.onNodeWithText(words(text)).getUnclippedBoundsInRoot()
            val again = button(R.string.auth_try_again)
            // The box ends 8 below its words and 8 above the button.
            assertNear(16.dp, again.getUnclippedBoundsInRoot().top - message.bottom)

            // The empty field is asked for, not the server.
            again.performClick()
            assertEquals(1, passwords.size)
            password.assertIsFocused().performTextInput("another")
        }
        button(R.string.auth_try_again).performClick()
        assertEquals(Triple(SERVER, "mara", "another"), passwords.last())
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
        for (tag in listOf("en", "de", "fr", "es", "ru")) for ((dp, size) in listOf(320 to 1f, 390 to 1f, 320 to 1.3f)) {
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
        var pairing by mutableStateOf(DevicePairingUiState(isSheetOpen = true))
        val sent = mutableListOf<String>()
        compose.setContent {
            SoulbeetTheme {
                QrScannerSheet(
                    pairingState = pairing,
                    initialServerUrl = SERVER,
                    startInManualMode = true,
                    onDismiss = {},
                    onQrScanned = {},
                    onSubmitManualCode = { _, code -> sent += code },
                    onConfirmCleartextQr = {},
                    onDismissCleartextQr = {},
                )
            }
        }
        val link = button(R.string.android_qr_link_device).assertIsNotEnabled().getUnclippedBoundsInRoot()
        field(R.string.android_qr_code_label).performTextInput("K7P4-M9X2")
        button(R.string.android_qr_link_device).performClick()
        pairing = pairing.copy(isRedeeming = true)
        val working = button(R.string.android_qr_connecting)
        assertEquals(link, working.getUnclippedBoundsInRoot())
        working.performClick()
        assertEquals(listOf("K7P4-M9X2"), sent)
        pairing = pairing.copy(isRedeeming = false, failure = SignInFailure.CodeRefused)
        val again = button(R.string.auth_try_again).getUnclippedBoundsInRoot()
        assertEquals(link, again)
        val message = compose.onNodeWithText(words(R.string.auth_code_refused))
        assertNear(16.dp, again.top - message.getUnclippedBoundsInRoot().bottom)
    }

    private fun assertNear(expected: Dp, actual: Dp) = assertEquals(expected.value, actual.value, 1f)
}
