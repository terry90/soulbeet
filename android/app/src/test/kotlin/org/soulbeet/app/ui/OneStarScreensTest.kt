package org.soulbeet.app.ui

import android.content.res.Configuration
import android.os.SystemClock
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.test.platform.app.InstrumentationRegistry
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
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
import org.soulbeet.app.data.SettingNotSaved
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
import org.soulbeet.media.R as MediaR

/** The settings in one state. What they ask for is noted in [asked]. */
@Composable
internal fun SettingsOf(
    state: AppUiState,
    asked: MutableList<String>,
    onDismissNotice: () -> Unit = {},
    onShortcut: (LibrarySecondaryAction) -> Unit = {},
) {
    SoulbeetTheme {
        SettingsSheet(
            state = state,
            onDismissNotice = onDismissNotice,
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
            onToggleWordTiming = { asked += "timing $it" },
            onRetryLibraryPreferences = { asked += "preferences" },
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
            onUndo = { asked += "undo $it" },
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

    /** A sheet measures its content once without an end, to know how high it is. */
    @Test
    fun theNoticeStandsInASheetWhoseHeightHasNoEnd() {
        shown = notice("Paper Lanterns")
        compose.setContent {
            SoulbeetTheme {
                CompositionLocalProvider(LocalOpenOneStarDeletion provides { asked += "settings" }) {
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        UndoNoticeBar(shown, { asked += "undo $it" }, Modifier.padding(16.dp))
                    }
                }
            }
        }
        compose.onNodeWithText(text(R.string.undo_one_star, "Paper Lanterns"), substring = true).assertIsDisplayed()
        compose.onNodeWithText(text(R.string.modal_undo)).performClick()
        assertEquals(listOf("undo rate:Paper Lanterns"), asked)
    }

    private fun notice(title: String, certain: Boolean = true) =
        UndoNotice("rate:$title", UndoMessage.OneStar(title, certain), SystemClock.elapsedRealtime() + 4_000)

    private val switch get() = compose.onNode(isToggleable() and hasText(text(R.string.settings_sharing_auto_delete_title)))
    private val notSaved get() = compose.onNodeWithText(
        text(R.string.settings_common_not_saved) + " " + text(R.string.errors_server_unreachable),
        useUnmergedTree = true,
    )
    private fun top(@StringRes id: Int) = compose.onNodeWithText(text(id), useUnmergedTree = true).getUnclippedBoundsInRoot().top

    @Test
    fun theSettingOpensAtTheSwitchAndWritesNothing() {
        state = state.copy(oneStar = OneStarUi(enabled = false))
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        showSettings()
        compose.focusSheet()
        switch.assertIsOff().assertTouchHeightIsEqualTo(48.dp).assertIsFocused()
        compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc)).assertExists()
        compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_protected)).assertExists()
        assertTrue(asked.isEmpty())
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
            "off" to OneStarUi(enabled = false),
            "on" to OneStarUi(enabled = true),
            "loading" to OneStarUi(loading = true),
            "saving" to OneStarUi(enabled = true, saving = true),
            "not-saved" to OneStarUi(enabled = true, refused = OneStarUi.Refusal(false, SettingNotSaved.NoAnswer)),
            "unknown" to OneStarUi(),
        )
        for ((name, one) in states) {
            // The spinner never comes to rest.
            compose.mainClock.autoAdvance = !one.saving
            compose.runOnIdle { state = state.copy(oneStar = one) }
            if (one.saving) compose.mainClock.advanceTimeBy(700) else compose.waitForIdle()
            assertEquals(name, places, rows.map(::top))
            compose.saveScreen("settings-$name")
            when (name) {
                "not-saved", "unknown" -> {
                    if (name == "not-saved") notSaved.assertIsDisplayed()
                    compose.onNodeWithText(text(R.string.android_common_retry)).performClick()
                }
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
        compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_offline)).assertExists()
        compose.saveScreen("settings-offline")
    }

    @Test
    fun theCarWarningStandsOnlyWithTheButtonItIsAbout() {
        state = AppUiState(config = PersistedAppConfig(librarySecondaryAction = LibrarySecondaryAction.DISLIKE_SKIP))
        showSettings()
        compose.onNodeWithText(text(R.string.settings_tab_general)).performClick()
        val warning = text(R.string.android_settings_auto_one_star_warning)
        val words = text(R.string.android_settings_auto_controls_sub)
        val chip = { compose.onNodeWithText(text(R.string.android_settings_auto_track_radio)) }
        compose.onNodeWithText(warning, substring = true).performScrollTo().assertExists()
        compose.onNodeWithText(words).assertDoesNotExist()
        compose.saveScreen("car-one-star")
        val place = chip().getUnclippedBoundsInRoot()
        chip().performClick()
        compose.onNodeWithText(warning, substring = true).assertDoesNotExist()
        assertEquals("The button stays under the finger", place, chip().getUnclippedBoundsInRoot())
        compose.onNodeWithText(words).performScrollTo()
        assertEquals(place, chip().getUnclippedBoundsInRoot())
        compose.saveScreen("car-track-radio")
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theCarWarningOnTheSmallestPhone() {
        state = AppUiState(config = PersistedAppConfig(librarySecondaryAction = LibrarySecondaryAction.DISLIKE_SKIP))
        showSettings()
        compose.onNodeWithText(text(R.string.settings_tab_general)).performClick()
        val warning = compose.onNodeWithText(text(R.string.android_settings_auto_one_star_warning), substring = true)
        warning.performScrollTo()
        warning.assertWhole()
        compose.saveScreen("car-one-star-de-320")
    }

    @Test
    fun theCarNamesItsButtonAsTheButtonIsNamed() {
        val app = RuntimeEnvironment.getApplication()
        for (language in listOf("en", "de", "fr", "es", "ru")) {
            val config = Configuration(app.resources.configuration).apply { setLocale(Locale.forLanguageTag(language)) }
            val words = app.createConfigurationContext(config)
            val button = words.getString(MediaR.string.auto_action_one_star_skip)
            assertEquals(language, button, words.getString(R.string.android_settings_auto_one_star))
            val warning = words.getString(R.string.android_settings_auto_one_star_warning)
            assertTrue("$language: $warning", warning.contains(button))
        }
    }

    @Test
    fun theNoticeKeepsItsHeightAndItsWarning() {
        compose.mainClock.autoAdvance = false
        shown = notice("Moth Lantern")
        showNotice()
        compose.mainClock.advanceTimeBy(300)
        val sentence = text(R.string.undo_one_star, "Moth Lantern")
        val height = compose.onNodeWithContentDescription(sentence).getUnclippedBoundsInRoot().height
        compose.assertSameRoomBelowAsBeside(compose.onNodeWithText(text(R.string.undo_one_star_link), useUnmergedTree = true))
        compose.saveScreen("notice")
        compose.onNodeWithText(text(R.string.undo_one_star_link)).performClick()
        compose.onNodeWithText(text(R.string.modal_undo)).assertHeightIsAtLeast(18.dp).performClick()
        assertEquals(listOf("settings", "undo rate:Moth Lantern"), asked)
        val undo = compose.onNodeWithText(text(R.string.modal_undo)).getUnclippedBoundsInRoot()
        assertEquals("The word ends where the sentence does", 390f - 16f - 16f, undo.right.value - 16f, 1f)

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
        val narrow = { title: String -> (title.length + 42 + 24) / 25 }
        assertEquals("Eight letters do not tell which song it is, so there is a third line", 33, shorten(long, narrow).length)
        assertEquals("What fits is not shortened", "a".repeat(13), shorten("a".repeat(13)) { (it.length + 90) / 26 })
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theLongestWordsFitOnTheSmallestPhone() {
        whyItWasNotSavedFits()
        compose.saveScreen("settings-de-320")
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun retryGetsALineOfItsOwnBeforeAWordIsBroken() {
        RuntimeEnvironment.setFontScale(2f)
        whyItWasNotSavedFits()
        assertTrue("Under the words", retry.getUnclippedBoundsInRoot().top >= notSaved.getUnclippedBoundsInRoot().bottom)
        compose.saveScreen("settings-de-320-large")
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun whyItWasNotSavedFitsInRussianToo() {
        RuntimeEnvironment.setFontScale(1.3f)
        // There is no room for more than the first sentence of the reason.
        whyItWasNotSavedFits(text(R.string.errors_server_unreachable).substringBefore(". ") + ".")
    }

    private val retry get() = compose.onNodeWithText(text(R.string.android_common_retry), useUnmergedTree = true)

    private fun whyItWasNotSavedFits(why: String = text(R.string.errors_server_unreachable)) {
        val said = text(R.string.settings_common_not_saved) + " " + why
        val notSaved = compose.onNodeWithText(said, useUnmergedTree = true)
        state = state.copy(oneStar = OneStarUi(enabled = true, refused = OneStarUi.Refusal(false, SettingNotSaved.NoAnswer)))
        showSettings()
        compose.focusSheet()
        notSaved.performScrollTo()
        val warning = compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc), useUnmergedTree = true)
        val title = compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_title), useUnmergedTree = true)
        for (words in listOf(title, warning, notSaved, retry)) words.assertWhole()
        val lineEnds = notSaved.layout().run { (0 until lineCount - 1).map { said[getLineEnd(it) - 1] } }
        assertTrue("Lines end where words do: $lineEnds", lineEnds.all { it == ' ' })
        val button = retry.getUnclippedBoundsInRoot()
        assertTrue("On the screen", button.right <= 320.dp - 20.dp)
        assertTrue("Under the warning", notSaved.getUnclippedBoundsInRoot().top >= warning.getUnclippedBoundsInRoot().bottom)
        // 12 in the card and 12 below it.
        assertTrue("In the card", button.bottom <= top(R.string.android_settings_share_history) - 24.dp)
    }

    @Test
    fun wordTimingShowsWhatIsSentAndWaitsForTheAccount() {
        state = state.copy(settingsAtOneStar = false, oneStar = OneStarUi(enabled = false), lrclibWordTiming = false)
        openLibrary()
        compose.saveScreen("settings-library-lyrics")
        compose.onNodeWithText(text(R.string.settings_scope_account)).assertIsDisplayed()
        compose.onNodeWithText(text(R.string.settings_lyrics_word_timing_desc)).assertIsDisplayed()
        val title = text(R.string.settings_lyrics_word_timing)
        val toggle = compose.onNode(isToggleable() and hasText(title))
        toggle.assertTouchHeightIsEqualTo(48.dp).assertIsOff().performClick()
        compose.runOnIdle { state = state.copy(wordTimingSaving = true) }
        toggle.assertIsOff().assertIsNotEnabled()
        compose.runOnIdle { state = state.copy(wordTimingSaving = false, lrclibWordTiming = true) }
        toggle.assertIsOn()
        compose.runOnIdle { state = state.copy(config = state.config.copy(offlineOnly = true)) }
        toggle.assertIsOn().assertIsNotEnabled()
        compose.runOnIdle {
            state = state.copy(
                config = state.config.copy(offlineOnly = false),
                lrclibWordTiming = null,
                wordTimingProblem = SettingNotSaved.NoAnswer,
            )
        }
        toggle.assertDoesNotExist()
        retry.performScrollTo().performClick()
        assertEquals(listOf("timing true", "preferences"), asked)
        compose.runOnIdle { state = state.copy(wordTimingProblem = null) }
        compose.onNodeWithText(title).assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun wordTimingExplainsWhatIsSentOnANarrowPhone() {
        RuntimeEnvironment.setFontScale(1.3f)
        state = state.copy(settingsAtOneStar = false, oneStar = OneStarUi(enabled = false), lrclibWordTiming = false)
        openLibrary()
        val detail = compose.onNodeWithText(text(R.string.settings_lyrics_word_timing_desc))
        detail.performScrollTo().assertWhole()
        compose.onNodeWithText(text(R.string.settings_lyrics_word_timing), useUnmergedTree = true).assertWhole()
        compose.saveScreen("settings-library-lyrics-de-320")
    }

    @Test
    fun theTextOfTheRedCardStandsInTheMiddleOfIt() {
        state = state.copy(settingsAtOneStar = false, oneStar = OneStarUi(enabled = false))
        openLibrary()
        val title = compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_title), useUnmergedTree = true)
        val warning = compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc), useUnmergedTree = true)
        val shares = compose.onNodeWithText(text(R.string.android_settings_accept_shares), useUnmergedTree = true)
        val sharesWords = compose.onNodeWithText(text(R.string.android_settings_accept_shares_sub), useUnmergedTree = true)
        val gap = { above: SemanticsNodeInteraction, below: SemanticsNodeInteraction ->
            below.getUnclippedBoundsInRoot().top - above.getUnclippedBoundsInRoot().bottom
        }
        // The switch is 32 high and the title 20, so there are 6 on each side of it.
        assertEquals(10f, gap(title, warning).value, 0.6f)
        assertEquals("The row above it has the same room", gap(shares, sharesWords).value, gap(title, warning).value, 0.6f)
        val room = title.getUnclippedBoundsInRoot().top - sharesWords.getUnclippedBoundsInRoot().bottom
        assertEquals("12 between the rows, 12 in the card, 6 beside the switch", 30f, room.value, 1f)
        compose.saveScreen("settings-library")
    }

    @Test
    fun theFrameGoesWithTheFirstPress() = theFrameGoes {
        compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc)).performClick()
    }

    @Test
    fun theFrameGoesWithTheFocus() = theFrameGoes {
        compose.onNodeWithText(text(R.string.android_settings_share_history))
            .performSemanticsAction(SemanticsActions.RequestFocus)
    }

    @Test
    fun theLinkMarksTheSwitchFromAnotherPage() = theLinkMarksTheSwitch {
        compose.onNodeWithText(text(R.string.settings_tab_general)).performClick()
    }

    @Test
    fun theLinkMarksTheSwitchOnThePageThatIsOpen() = theLinkMarksTheSwitch {
        compose.onNodeWithText(text(R.string.settings_tab_library)).performClick()
    }

    @Test
    fun theLinkMarksTheSwitchOnAPageThatWasOpenBefore() = theLinkMarksTheSwitch {
        compose.onNodeWithText(text(R.string.settings_tab_library)).performClick()
        compose.onNodeWithContentDescription(text(R.string.android_search_back_to_name, text(R.string.android_settings_title)))
            .performClick()
        compose.onNodeWithText(text(R.string.settings_tab_general)).performClick()
    }

    private fun theLinkMarksTheSwitch(from: () -> Unit) {
        state = state.copy(
            settingsAtOneStar = false,
            oneStar = OneStarUi(enabled = false),
            undoNotice = notice("Moth Lantern"),
        )
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        compose.setContent {
            CompositionLocalProvider(LocalOpenOneStarDeletion provides { state = state.copy(settingsAtOneStar = true) }) {
                SettingsOf(state, asked)
            }
        }
        compose.focusSheet()
        from()
        compose.onNodeWithText(text(R.string.undo_one_star_link)).performClick()
        compose.waitForIdle()
        theFrameStandsUntil {
            compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc)).performClick()
        }
    }

    private fun theFrameGoes(with: () -> Unit) {
        state = state.copy(oneStar = OneStarUi(enabled = false))
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        showSettings()
        compose.focusSheet()
        theFrameStandsUntil(with)
    }

    private fun theFrameStandsUntil(with: () -> Unit) {
        switch.assertIsFocused()
        val framed = compose.drawScreen()
        val box = compose.onNodeWithText(text(R.string.settings_sharing_auto_delete_desc)).fetchSemanticsNode().boundsInWindow
        val inset = (16 * RuntimeEnvironment.getApplication().resources.displayMetrics.density).toInt()
        val x = box.left.toInt() - inset + 1
        val y = box.center.y.toInt()
        val frame = framed.getPixel(x, y)
        assertEquals("It is there until then", frame, compose.drawScreen().getPixel(x, y))
        with()
        compose.waitForIdle()
        assertNotEquals(frame, compose.drawScreen().getPixel(x, y))
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theLongestNoticeFitsOnTheSmallestPhone() {
        compose.mainClock.autoAdvance = false
        shown = notice("Moth Lantern in the Greenhouse, Third Version")
        showNotice()
        compose.mainClock.advanceTimeBy(300)
        val undo = compose.onNodeWithText(text(R.string.modal_undo)).getUnclippedBoundsInRoot()
        val link = compose.onNodeWithText(text(R.string.undo_one_star_link), useUnmergedTree = true)
        assertTrue("$link beside $undo", link.getUnclippedBoundsInRoot().right <= undo.left)
        assertTrue("The song can be told from others", shownSentence().contains("Moth Lantern"))
        compose.assertSameRoomBelowAsBeside(link)
        compose.saveScreen("notice-ru-320")
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun undoGetsALineOfItsOwnBeforeAWordIsBroken() {
        RuntimeEnvironment.setFontScale(2f)
        compose.mainClock.autoAdvance = false
        shown = notice("Moth Lantern in the Greenhouse, Third Version")
        showNotice()
        compose.mainClock.advanceTimeBy(300)
        val link = compose.onNodeWithText(text(R.string.undo_one_star_link), useUnmergedTree = true)
        val undo = compose.onNodeWithText(text(R.string.modal_undo), useUnmergedTree = true)
        val words = text(R.string.undo_one_star_link)
        val lines = link.layout().run { (0 until lineCount - 1).map { words[getLineEnd(it) - 1] } }
        assertTrue("Lines end where words do: $lines", lines.all { it == ' ' })
        assertTrue("$link above $undo", link.getUnclippedBoundsInRoot().bottom <= undo.getUnclippedBoundsInRoot().top)
        undo.assertIsDisplayed()
        val text = link.layout()
        val last = text.lineCount - 1
        val start = link.fetchSemanticsNode().positionInRoot
        val screen = compose.drawScreen()
        val besideTheLastWord = (6..18).map { dp ->
            val x = start.x + text.getLineRight(last) + with(compose.density) { dp.dp.toPx() }
            screen.getPixel(x.toInt(), (start.y + (text.getLineTop(last) + text.getLineBottom(last)) / 2).toInt())
        }
        assertTrue("The arrow is there", besideTheLastWord.distinct().size > 1)
        compose.saveScreen("notice-ru-320-large")
    }

    /** The sentence as it is drawn. A screen reader hears the whole title. */
    private fun shownSentence(): String = compose.onNode(
        SemanticsMatcher("the sentence") { node ->
            node.config.getOrNull(SemanticsProperties.ContentDescription)?.any { "Moth" in it } == true
        },
    ).layout().layoutInput.text.text

    private fun openLibrary() {
        showSettings()
        compose.onNodeWithText(text(R.string.settings_tab_library)).performClick()
        compose.waitForIdle()
    }


    /** Nothing is cut off, and the box is as large as what is written in it. */
    private fun SemanticsNodeInteraction.assertWhole() {
        val layout = layout()
        val box = fetchSemanticsNode().size
        val lines = layout.multiParagraph
        val said = "${layout.layoutInput.text}: longest word ${lines.minIntrinsicWidth}, ${lines.height} high, in $box"
        assertTrue(said, lines.minIntrinsicWidth <= box.width + 1f && lines.height <= box.height + 1f && !lines.didExceedMaxLines)
    }
}
