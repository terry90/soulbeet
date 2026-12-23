package org.soulbeet.app.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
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
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.SettingsSheet
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.media.MediaPlaybackUiState

/** What the settings say of playback. SOULBEET_SCREENSHOT_DIR saves the screens in their states. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class PlaybackSettingsTest {
    @get:Rule val compose = createComposeRule()

    private var state by mutableStateOf(app(playback()))
    private val asked = mutableListOf<String>()

    private fun app(playback: MediaPlaybackUiState) =
        AppUiState(playback = playback, shareNotificationPreferenceLoaded = true)

    private fun playback(
        sync: FfiEndlessSync = FfiEndlessSync.CURRENT,
        on: Boolean = true,
        notSaved: Boolean = false,
    ) = MediaPlaybackUiState(endlessSync = sync, endlessEnabled = on, endlessNotSaved = notSaved)

    private fun text(@StringRes id: Int) = RuntimeEnvironment.getApplication().getString(id)

    private fun showSettings() {
        compose.setContent {
            SoulbeetTheme {
                SettingsSheet(
                    state = state,
                    onDismiss = {},
                    onToggleOled = {},
                    onSelectAutoSecondaryAction = {},
                    onSelectQualityProfile = {},
                    onSelectReplayGainMode = { asked += "volume $it" },
                    onChangeReplayGainPreampDb = {},
                    onToggleEndlessEnabled = { asked += "continue $it" },
                    onSelectEndlessFeel = { asked += "variety $it" },
                    onResetEndlessTiming = {},
                    onRetryEndless = { asked += "retry" },
                    onResolveEndless = { asked += "keep mine $it" },
                    history = DiscoveryHistoryState(),
                    onChangeHistory = {},
                    onRetryHistory = {},
                    onOpenTasteAndWeather = {},
                    onSelectCacheQuota = {},
                    onSelectDownloadFolder = {},
                    onClearUnpinnedCache = {},
                    onToggleAcceptShares = {},
                    onRetryAcceptShares = {},
                    onOpenShareHistory = {},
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
    }

    private fun open(@StringRes page: Int) {
        compose.onNodeWithText(text(page)).performScrollTo().performClick()
        compose.focusSheet()
    }

    private fun words(@StringRes id: Int) = compose.onNodeWithText(text(id), useUnmergedTree = true)
    private fun box(@StringRes id: Int) = words(id).getUnclippedBoundsInRoot()
    private val continuing get() = compose.onNode(isToggleable() and hasText(text(R.string.android_settings_endless_title)))
    private val queueLink get() = compose.onNode(hasText(text(R.string.settings_advanced_queue)) and hasClickAction())
    private val volumeLink
        get() = compose.onNode(hasContentDescription(text(R.string.android_settings_replaygain_title), substring = true) and hasClickAction())
    private val balanced get() = compose.onNodeWithText(text(R.string.android_endless_feel_balanced))

    private fun press(@StringRes id: Int) =
        compose.onNode(hasText(text(id)) and hasClickAction()).performSemanticsAction(SemanticsActions.OnClick)

    @Test
    fun eachChoiceStandsUnderWhatItCountsFor() {
        showSettings()
        open(R.string.settings_tab_general)
        val order = listOf(
            R.string.settings_scope_device,
            R.string.android_settings_volume_switch,
            R.string.settings_audio_rg_track,
            R.string.settings_scope_account,
            R.string.android_settings_endless_title,
            R.string.settings_advanced_queue,
            R.string.android_settings_endless_feel,
        ).map { box(it).top }
        assertEquals(order.sorted(), order)
        words(R.string.android_settings_replaygain_title).assertDoesNotExist()
        words(R.string.settings_scope_device).assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.Heading))
        compose.saveScreen("playback-general-${suffix()}")
        volumeLink.assertTouchHeightIsEqualTo(48.dp).performClick()
        assertTrue(box(R.string.settings_scope_device).bottom <= box(R.string.android_settings_replaygain_title).top)
        words(R.string.settings_scope_account).assertDoesNotExist()
        compose.saveScreen("playback-volume-page")
        compose.onNodeWithContentDescription(backTo(R.string.settings_tab_general)).performClick()
        queueLink.performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        assertTrue(box(R.string.settings_scope_account).bottom <= box(R.string.android_settings_endless_batch).top)
        words(R.string.settings_scope_device).assertDoesNotExist()
        compose.saveScreen("playback-queue-page")
        assertTrue(asked.toString(), asked.isEmpty())
    }

    private fun suffix() = RuntimeEnvironment.getApplication().resources.configuration.locales[0].language

    private fun backTo(@StringRes page: Int) =
        RuntimeEnvironment.getApplication().getString(R.string.android_search_back_to_name, text(page))

    @Test
    fun theFoldedRowsOfAdvancedCarryNoLabel() {
        showSettings()
        open(R.string.settings_tab_advanced)
        words(R.string.settings_scope_device).assertDoesNotExist()
        words(R.string.settings_scope_account).assertDoesNotExist()
    }

    @Test
    fun theLinkOfVolumeNamesTheMethodAlsoWhenItIsOff() {
        showSettings()
        open(R.string.settings_tab_general)
        val arrow = volumeLink.getUnclippedBoundsInRoot()
        for ((mode, label) in listOf("album" to R.string.settings_audio_rg_album, "off" to R.string.settings_audio_rg_off)) {
            state = state.copy(config = PersistedAppConfig(replayGainMode = mode))
            compose.onNodeWithText(text(label), useUnmergedTree = true).assertExists()
            assertEquals(arrow, volumeLink.getUnclippedBoundsInRoot())
        }
    }

    private val states = listOf(
        "current" to playback(),
        "loading" to playback(FfiEndlessSync.LOADING),
        "unavailable" to playback(FfiEndlessSync.UNAVAILABLE),
        "offline" to playback(FfiEndlessSync.OFFLINE),
        "failed" to playback(FfiEndlessSync.FAILED),
        "conflict" to playback(FfiEndlessSync.CONFLICT),
        "not-saved" to playback(notSaved = true),
        "off" to playback(on = false),
    )

    private val said = mapOf(
        "loading" to R.string.android_settings_loading_pref,
        "unavailable" to R.string.android_settings_endless_unavailable,
        "offline" to R.string.android_settings_endless_offline,
        "failed" to R.string.android_settings_endless_failed,
        "conflict" to R.string.android_settings_endless_conflict,
        "not-saved" to R.string.settings_common_not_saved,
    )

    private fun nothingMoves(size: String) {
        showSettings()
        open(R.string.settings_tab_general)
        queueLink.performScrollTo()
        fun places() = listOf(
            box(R.string.settings_scope_account),
            box(R.string.android_settings_endless_title),
            queueLink.getUnclippedBoundsInRoot(),
            box(R.string.android_settings_endless_feel),
            box(R.string.settings_language_label),
        )
        val first = places()
        for ((name, playback) in states) {
            state = state.copy(playback = playback)
            compose.waitForIdle()
            assertEquals(name, first, places())
            // Failed and unavailable may keep the first sentence only.
            val start = text(said[name] ?: R.string.settings_endless_continuation_description)
                .substringBefore(". ").removeSuffix(".")
            val linkTop = queueLink.fetchSemanticsNode().positionInRoot.y
            val words = compose.onAllNodes(hasText(start, substring = true), useUnmergedTree = true).fetchSemanticsNodes()
            assertTrue(name, words.isNotEmpty())
            assertTrue(name, words.all { it.positionInRoot.y + it.size.height <= linkTop + 1f })
            if (name == "failed" || name == "unavailable") {
                val retry = compose.onNode(hasText(text(R.string.android_common_retry)) and hasClickAction())
                assertTrue(name, retry.getUnclippedBoundsInRoot().bottom <= first[2].top)
            }
            assertNoWordIsCut(name)
            compose.saveScreen("playback-$name-$size")
        }
    }

    private fun assertNoWordIsCut(name: String) {
        val nodes = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult), useUnmergedTree = true)
        // Only what this page says of playback, which ends where the language begins.
        val end = words(R.string.settings_language_label).fetchSemanticsNode().positionInRoot.y
        for ((index, node) in nodes.fetchSemanticsNodes().withIndex()) {
            if (node.positionInRoot.y >= end) continue
            val layout = nodes[index].layout()
            val words = layout.layoutInput.text.text
            for (line in 0 until layout.lineCount - 1) {
                val end = layout.getLineEnd(line)
                assertTrue("$name cuts \"$words\"", words[end - 1].isWhitespace() || words[end - 1] == '-' || words[end].isWhitespace())
            }
            val whole = (0 until layout.lineCount).none {
                layout.isLineEllipsized(it) || layout.getLineRight(it) - layout.getLineLeft(it) > layout.size.width + 1f
            } && layout.getLineEnd(layout.lineCount - 1) == words.length && layout.multiParagraph.height <= layout.size.height + 1f
            assertTrue("$name loses a part of \"$words\"", whole)
        }
    }

    @Test
    fun nothingMovesWhateverBecomesOfTheAccount() = nothingMoves("en")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesInGermanOnANarrowPhone() = nothingMoves("de-320")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi", fontScale = 1.3f)
    fun nothingMovesInRussianWithLargeText() = nothingMoves("ru-320-130")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun nothingMovesInGermanWithTheLargestText() = nothingMoves("de-320-200")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun nothingMovesInRussianWithTheLargestText() = nothingMoves("ru-320-200")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theGroupsInGerman() {
        showSettings()
        open(R.string.settings_tab_general)
        compose.saveScreen("playback-general-de")
    }

    @Test
    fun whatIsNotKnownIsNeitherOnNorOff() {
        state = app(playback(FfiEndlessSync.LOADING))
        showSettings()
        open(R.string.settings_tab_general)
        for (sync in listOf(FfiEndlessSync.LOADING, FfiEndlessSync.UNAVAILABLE)) {
            state = state.copy(playback = playback(sync))
            continuing.assertDoesNotExist()
            balanced.assertIsNotEnabled()
        }
        queueLink.assertExists()
        press(R.string.android_common_retry)
        assertEquals(listOf("retry"), asked)
    }

    @Test
    fun varietyStaysAndRestsWhileContinuingIsOff() {
        state = app(playback(on = false))
        showSettings()
        open(R.string.settings_tab_general)
        continuing.assertIsOff()
        balanced.performScrollTo().assertIsSelected().assertIsNotEnabled()
        compose.onNodeWithText(text(R.string.android_endless_feel_adventurous)).performClick()
        assertTrue(asked.toString(), asked.isEmpty())
    }

    @Test
    fun aChangeThatWasNotSavedSaysSoBesideWhatIsSaved() {
        state = app(playback(on = false, notSaved = true))
        showSettings()
        open(R.string.settings_tab_general)
        words(R.string.settings_common_not_saved).assertExists()
        continuing.assertIsOff().assertIsEnabled()
    }

    @Test
    fun aDoubleTapOnAVarietyDoesNotAnswerTheQuestionThatTookItsPlace() {
        showSettings()
        open(R.string.settings_tab_general)
        continuing.assertIsOn()
        val adventurous = compose.onNodeWithText(text(R.string.android_endless_feel_adventurous))
        adventurous.performScrollTo().performClick()
        state = state.copy(playback = playback(FfiEndlessSync.CONFLICT))
        continuing.assertIsNotEnabled()
        balanced.assertDoesNotExist()
        val mine = compose.onNodeWithText(text(R.string.android_settings_endless_keep_local))
        mine.assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("variety adventurous"), asked)
        compose.mainClock.advanceTimeBy(600)
        org.robolectric.shadows.ShadowSystemClock.advanceBy(java.time.Duration.ofMillis(600))
        mine.performClick()
        assertEquals(listOf("variety adventurous", "keep mine true"), asked)
        org.robolectric.shadows.ShadowSystemClock.advanceBy(java.time.Duration.ofMillis(600))
        press(R.string.android_settings_endless_use_server)
        assertEquals("keep mine false", asked.last())
    }
}
