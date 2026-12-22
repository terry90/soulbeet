package org.soulbeet.app.ui

import android.os.SystemClock
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DiscoveryHistoryState
import org.soulbeet.app.R
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.LocalOpenOneStarDeletion
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.components.shorten
import org.soulbeet.app.ui.screens.SettingsSheet
import org.soulbeet.media.LibrarySecondaryAction

/** The settings in one state. What they ask for is noted in [asked]. */
@Composable
internal fun SettingsOf(state: AppUiState, asked: MutableList<String>, onShortcut: (LibrarySecondaryAction) -> Unit = {}) {
    SoulbeetTheme {
        SettingsSheet(
            state = state,
            onDismiss = { asked += "dismiss" },
            onToggleOled = {},
            onSelectAutoSecondaryAction = onShortcut,
            onSelectQualityProfile = {},
            onSelectReplayGainMode = {},
            onChangeReplayGainPreampDb = {},
            onResetEndlessTiming = {},
            onRetryEndless = {},
            onResolveEndless = {},
            history = DiscoveryHistoryState(),
            onChangeHistory = {},
            onRetryHistory = {},
            onOpenTasteAndWeather = {},
            onSelectCacheQuota = {},
            onSelectDownloadFolder = {},
            onClearUnpinnedCache = {},
            onToggleAcceptShares = { asked += "accept $it" },
            onRetryAcceptShares = {},
            onOpenShareHistory = {},
            onChangeOneStar = { asked += "delete $it" },
            onRetryOneStar = { asked += "read" },
            onOpenChangePassword = {},
            onOpenLinkDevice = {},
            onDismissChangePassword = {},
            onSubmitChangePassword = { _, _ -> },
            onTriggerSync = {},
            onDrainOutbox = {},
            onSignOut = {},
        )
    }
}

/** SOULBEET_SCREENSHOT_DIR saves the screens in their states. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class OneStarScreensTest {
    @get:Rule val compose = createComposeRule()

    private var state by mutableStateOf(AppUiState(settingsAtOneStar = true, acceptShares = true))
    private var shown by mutableStateOf<UndoNotice?>(null)
    private val asked = mutableListOf<String>()

    private fun text(@StringRes id: Int, vararg args: Any) = RuntimeEnvironment.getApplication().getString(id, *args)

    private fun showSettings() = compose.setContent {
        SettingsOf(state, asked) { state = state.copy(config = state.config.copy(librarySecondaryAction = it)) }
    }

    private fun showNotice() = compose.setContent {
        SoulbeetTheme {
            CompositionLocalProvider(LocalOpenOneStarDeletion provides { asked += "settings" }) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
                    UndoNoticeBar(shown, { asked += "undo $it" }, Modifier.padding(16.dp))
                }
            }
        }
    }

    private fun notice(title: String, certain: Boolean = true) =
        UndoNotice("rate:$title", UndoMessage.OneStar(title, certain), SystemClock.elapsedRealtime() + 4_000)

    private val switch get() = compose.onNode(isToggleable() and hasText(text(R.string.settings_sharing_auto_delete_title)))
    private fun top(@StringRes id: Int) = compose.onNodeWithText(text(id), useUnmergedTree = true).getUnclippedBoundsInRoot().top

    @Test
    fun theSettingOpensAtTheSwitchAndWritesNothing() {
        state = state.copy(oneStar = OneStarUi(enabled = false))
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        showSettings()
        compose.focusSheet()
        switch.assertIsOff().assertHeightIsAtLeast(48.dp).assertIsFocused()
        compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc)).assertExists()
        compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_protected)).assertExists()
        assertTrue(asked.isEmpty())
        compose.saveScreen("settings-off")
        // The words are read more often than the switch is meant.
        compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc)).performClick()
        // Nor does a second press on what opened the setting count.
        switch.performClick()
        assertTrue(asked.isEmpty())
        compose.mainClock.advanceTimeBy(600)
        switch.performClick()
        assertEquals(listOf("delete true"), asked)
    }

    @Test
    fun nothingMovesWhateverBecomesOfTheSwitch() {
        state = state.copy(oneStar = OneStarUi(enabled = true))
        showSettings()
        compose.focusSheet()
        switch.assertIsOn()
        val rows = listOf(
            R.string.android_settings_accept_shares,
            R.string.settings_sharing_auto_delete_title,
            R.string.android_settings_share_history,
        )
        val places = rows.map(::top)
        val states = mapOf(
            "on" to OneStarUi(enabled = true),
            "loading" to OneStarUi(loading = true),
            "saving" to OneStarUi(enabled = true, saving = true),
            "not-saved" to OneStarUi(enabled = true, refused = false),
            "unknown" to OneStarUi(),
        )
        for ((name, one) in states) {
            // The spinner never comes to rest.
            compose.mainClock.autoAdvance = !one.saving
            compose.runOnIdle { state = state.copy(oneStar = one) }
            if (one.saving) compose.mainClock.advanceTimeBy(200) else compose.waitForIdle()
            assertEquals(name, places, rows.map(::top))
            compose.saveScreen("settings-$name")
            when (name) {
                "not-saved", "unknown" -> compose.onNodeWithText(text(R.string.android_common_retry)).performClick()
                "loading" -> switch.assertDoesNotExist()
            }
            compose.mainClock.autoAdvance = true
        }
        assertEquals(listOf("delete false", "read"), asked)

        compose.runOnIdle {
            state = state.copy(oneStar = OneStarUi(), config = PersistedAppConfig(offlineOnly = true))
        }
        // Offline there is more to read further up. Between the rows nothing moves.
        assertEquals(places.zipWithNext { a, b -> b - a }, rows.map(::top).zipWithNext { a, b -> b - a })
        switch.assertDoesNotExist()
        compose.onNodeWithText(text(R.string.settings_desktop_shares_offline_hint)).assertExists()
        compose.saveScreen("settings-offline")
    }

    @Test
    fun theCarWarningStandsOnlyWithTheButtonItIsAbout() {
        state = AppUiState(config = PersistedAppConfig(librarySecondaryAction = LibrarySecondaryAction.DISLIKE_SKIP))
        showSettings()
        compose.onNodeWithText(text(R.string.settings_tab_general)).performClick()
        val warning = text(R.string.android_settings_auto_one_star_warning)
        compose.onNodeWithText(warning, substring = true).performScrollTo().assertExists()
        compose.saveScreen("car-one-star")
        compose.onNodeWithText(text(R.string.android_settings_auto_track_radio)).performClick()
        compose.onNodeWithText(warning, substring = true).assertDoesNotExist()
        compose.onNodeWithText(text(R.string.android_settings_auto_controls_sub)).performScrollTo()
        compose.saveScreen("car-track-radio")
    }

    @Test
    fun theNoticeKeepsItsHeightAndItsWarning() {
        compose.mainClock.autoAdvance = false
        shown = notice("Moth Lantern")
        showNotice()
        compose.mainClock.advanceTimeBy(300)
        val sentence = text(R.string.undo_one_star, "Moth Lantern")
        val height = compose.onNodeWithContentDescription(sentence).getUnclippedBoundsInRoot().height
        compose.saveScreen("notice")
        compose.onNodeWithText(text(R.string.undo_one_star_link)).performClick()
        compose.onNodeWithText(text(R.string.modal_undo)).assertHeightIsAtLeast(18.dp).performClick()
        assertEquals(listOf("settings", "undo rate:Moth Lantern"), asked)
        val undo = compose.onNodeWithText(text(R.string.modal_undo)).getUnclippedBoundsInRoot()
        assertEquals("The word ends where the sentence does", 390f - 16f - 16f, undo.right.value - 12f, 1f)

        val long = "Moth Lantern in the Greenhouse, Third Version for Two Pianos and a Very Small Orchestra"
        compose.runOnIdle { shown = notice(long, certain = false) }
        compose.mainClock.advanceTimeBy(300)
        val whole = compose.onNodeWithContentDescription(text(R.string.undo_one_star_unknown, long))
        assertEquals(height, whole.getUnclippedBoundsInRoot().height)
        compose.saveScreen("notice-unknown")
    }

    @Test
    fun aTitleIsShortenedOnlyAsFarAsItMust() {
        val lines = { title: String -> (title.length + 30 + 39) / 40 }
        assertEquals("Moth Lantern", shorten("Moth Lantern", lines))
        val long = "a".repeat(200)
        assertEquals(50, shorten(long, lines).length)
        assertEquals("Where not even three dots fit in two lines, three are taken", "…", shorten(long) { if (it == "…") 3 else 4 })
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theLongestWordsFitOnTheSmallestPhone() {
        state = state.copy(oneStar = OneStarUi(enabled = true, refused = false))
        showSettings()
        compose.focusSheet()
        compose.onNodeWithText(text(R.string.android_common_retry)).assertExists()
        compose.saveScreen("settings-de-320")
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theLongestNoticeFitsOnTheSmallestPhone() {
        compose.mainClock.autoAdvance = false
        shown = notice("Moth Lantern in the Greenhouse, Third Version")
        showNotice()
        compose.mainClock.advanceTimeBy(300)
        val undo = compose.onNodeWithText(text(R.string.modal_undo)).getUnclippedBoundsInRoot()
        val link = compose.onNodeWithText(text(R.string.undo_one_star_link)).getUnclippedBoundsInRoot()
        assertTrue("$link beside $undo", link.right <= undo.left)
        compose.saveScreen("notice-ru-320")
    }
}
