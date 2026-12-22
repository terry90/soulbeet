package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.media.LibrarySecondaryAction

/** Shows its content again after every turn, as the app does. */
class TurningActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { shown() }
    }

    companion object {
        var shown: @Composable () -> Unit = {}
    }
}

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class OneStarTurnedPhoneTest {
    @get:Rule val compose = createEmptyComposeRule()

    private val asked = mutableListOf<String>()
    private val switch
        get() = compose.onNode(isToggleable() and hasText(text(R.string.settings_sharing_auto_delete_title)))

    private fun text(id: Int, vararg args: Any) = RuntimeEnvironment.getApplication().getString(id, *args)

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app.packageManager).addActivityIfNotPresent(ComponentName(app, TurningActivity::class.java))
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
    }

    /** Runs [check] upright, on the side and upright again, with normal and with doubled text. */
    private fun turning(content: @Composable () -> Unit, start: () -> Unit, check: (turned: Boolean) -> Unit) {
        for (scale in listOf(1f, 2f)) {
            RuntimeEnvironment.setQualifiers("+w390dp-h844dp-port")
            RuntimeEnvironment.setFontScale(scale)
            TurningActivity.shown = content
            ActivityScenario.launch(TurningActivity::class.java).use { scenario ->
                start()
                check(false)
                for (side in listOf("+w844dp-h390dp-land", "+w390dp-h844dp-port")) {
                    RuntimeEnvironment.setQualifiers(side)
                    scenario.recreate()
                    compose.waitForIdle()
                    check(true)
                }
            }
        }
        assertTrue("Turning the phone asks for nothing: $asked", asked.isEmpty())
    }

    @Test
    fun theSettingStaysOpenAtTheSwitchAndIsNotChanged() {
        val state = AppUiState(settingsAtOneStar = true, acceptShares = true, oneStar = OneStarUi(enabled = false))
        turning({ SettingsOf(state, asked) }, start = {}) { turned ->
            compose.focusSheet()
            switch.performScrollTo().assertIsOff()
            if (turned) switch.assertIsNotFocused() else switch.assertIsFocused()
        }
    }

    @Test
    fun aSettingThatWasNotSavedStillOffersRetry() {
        val state = AppUiState(acceptShares = true, oneStar = OneStarUi(enabled = false, refused = true))
        val library = { compose.onNodeWithText(text(R.string.settings_tab_library)).performScrollTo().performClick() }
        turning({ SettingsOf(state, asked) }, start = { library() }) {
            compose.onNodeWithText(text(R.string.android_common_retry)).performScrollTo().assertExists()
            switch.assertIsOff()
        }
    }

    @Test
    fun theWarningOfTheCarStaysOnItsPage() {
        val state = AppUiState(config = PersistedAppConfig(librarySecondaryAction = LibrarySecondaryAction.DISLIKE_SKIP))
        val general = { compose.onNodeWithText(text(R.string.settings_tab_general)).performScrollTo().performClick() }
        turning({ SettingsOf(state, asked) }, start = { general() }) {
            compose.onNodeWithText(text(R.string.android_settings_auto_one_star_warning), substring = true)
                .performScrollTo().assertExists()
        }
    }

    @Test
    fun theNoticeStaysAndNothingIsTakenBackOrSent() {
        val notice = UndoNotice("rate:moth", UndoMessage.OneStar("Moth", true), SystemClock.elapsedRealtime() + 60_000)
        val content = @Composable { SoulbeetTheme { Box { UndoNoticeBar(notice, { asked += "undo $it" }) } } }
        turning(content, start = {}) {
            compose.onNodeWithText(text(R.string.modal_undo)).assertExists()
        }
        assertEquals(emptyList<String>(), asked)
    }
}
