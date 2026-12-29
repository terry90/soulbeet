package org.soulbeet.app.ui

import android.app.Application
import android.content.Intent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.robolectric.shadows.ShadowToast
import org.soulbeet.app.AppUiState
import org.soulbeet.app.data.OfflineChange
import org.soulbeet.app.data.OfflineChange.Step
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.NothingSaved
import org.soulbeet.app.ui.screens.OfflineCard
import org.soulbeet.app.ui.screens.OfflineSwitch
import org.soulbeet.media.LocalizedContext
import java.time.Duration

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class OfflineCardTest {
    @get:Rule
    val compose = createComposeRule()

    private var on by mutableStateOf(false)
    private var change by mutableStateOf<OfflineChange?>(null)
    private val wishes = mutableListOf<Boolean>()

    private fun later() = ShadowSystemClock.advanceBy(Duration.ofMillis(600))

    @Test
    fun theSwitchAsksForWhatItDoesNotShow() {
        compose.setContent { SoulbeetTheme { OfflineSwitch(on, change) { wishes += it } } }
        val switch = compose.onNode(isToggleable())
        switch.assertIsOff().performClick()
        switch.performClick()
        assertEquals("a double tap is one press", listOf(true), wishes)

        change = OfflineChange(true, Step.SAVING)
        later()
        switch.assertIsOn().performClick()
        assertEquals("nothing while it is being saved", listOf(true), wishes)

        change = OfflineChange(true, Step.FAILED)
        later()
        compose.onNodeWithText("Couldn’t save this setting").assertIsDisplayed()
        compose.onNodeWithText("Retry").performClick()
        assertEquals(listOf(true, true), wishes)

        on = true
        change = null
        later()
        switch.assertIsOn().performClick()
        assertEquals(listOf(true, true, false), wishes)

        on = false
        change = OfflineChange(false, Step.CONNECTING)
        switch.assertIsOff()
    }

    @Test
    fun theCardKeepsItsHeightInEveryLanguage() {
        var language by mutableStateOf("en")
        var fontScale by mutableStateOf(1f)
        var width by mutableStateOf(320)
        compose.setContent {
            val context = LocalizedContext.wrap(LocalContext.current, language)
            CompositionLocalProvider(
                LocalContext provides context,
                LocalConfiguration provides context.resources.configuration,
                LocalDensity provides Density(LocalDensity.current.density, fontScale),
            ) {
                SoulbeetTheme {
                    Box(Modifier.width(width.dp).testTag("card")) {
                        val config = AppUiState().config.copy(offlineOnly = on)
                        OfflineCard(AppUiState(config = config, offlineChange = change)) {}
                    }
                }
            }
        }
        val broken = mutableListOf<String>()
        for (tag in listOf("en", "de", "es", "fr", "ru")) {
            for (scale in listOf(1f, 1.5f, 2f)) {
                for (wide in listOf(288, 358)) {
                    language = tag
                    fontScale = scale
                    width = wide
                    val heights = listOf(
                        false to null,
                        true to null,
                        false to OfflineChange(true, Step.SAVING),
                        false to OfflineChange(true, Step.FAILED),
                        true to OfflineChange(false, Step.FAILED),
                    ).map { (saved, step) ->
                        on = saved
                        change = step
                        compose.waitForIdle()
                        broken += compose.brokenWords().map { "$tag $scale $wide $it" }
                        compose.onNodeWithTag("card").getUnclippedBoundsInRoot().let { it.bottom - it.top }
                    }
                    assertEquals("$tag $scale $wide", 1, heights.distinct().size)
                }
            }
        }
        assertEquals(emptyList<String>(), broken.distinct())
    }

    @Test
    fun lostFolderCanBeChosenAgainWhenThePickerReturns() {
        compose.setContent {
            SoulbeetTheme {
                NothingSaved(AppUiState(downloadFolderLost = true), onGoOnline = { error("went online") }) {
                    error("no folder chosen")
                }
            }
        }
        compose.onNodeWithText("Choose folder").tryWithoutFolderPicker()
    }

    @Test
    fun withNothingSavedTheListSaysWhy() {
        var state by mutableStateOf(AppUiState())
        var online = 0
        compose.setContent { SoulbeetTheme { NothingSaved(state, onGoOnline = { online++ }, onChooseFolder = {}) } }
        compose.onNodeWithText("No music saved on this phone").assertIsDisplayed()
        compose.onNodeWithText("Go online").performClick()
        assertEquals(1, online)

        state = AppUiState(offlineChange = OfflineChange(false, Step.CONNECTING))
        compose.onNodeWithText("No music saved on this phone").assertIsDisplayed()
        compose.onNodeWithText("Go online").performClick()
        assertEquals("held back until the server has answered", 1, online)

        state = AppUiState(downloadFolderLost = true)
        compose.onNodeWithText("Can’t open the folder with your music").assertIsDisplayed()
        compose.onNodeWithText("Choose folder").assertIsDisplayed()
    }
}

internal fun SemanticsNodeInteraction.tryWithoutFolderPicker() {
    val app = shadowOf(ApplicationProvider.getApplicationContext<Application>())
    app.checkActivities(true)
    try {
        performClick()
        assertEquals("Can’t open the folder with your music", ShadowToast.getTextOfLatestToast())
    } finally {
        app.checkActivities(false)
    }
    performClick()
    assertEquals(Intent.ACTION_OPEN_DOCUMENT_TREE, app.nextStartedActivity?.action)
}
