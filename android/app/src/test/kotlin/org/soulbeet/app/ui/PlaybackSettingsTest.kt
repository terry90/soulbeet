package org.soulbeet.app.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.width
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
import java.time.Duration
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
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
                    onToggleFollowPlayingDevice = {
                        asked += "follow $it"
                        state = state.copy(config = state.config.copy(followPlayingDevice = it))
                    },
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
                    onRetryLibraryPreferences = {},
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
        compose.saveScreen("playback-advanced-${suffix()}")
    }

    @Test
    fun automaticControlIsOptionalInAdvanced() {
        showSettings()
        open(R.string.settings_tab_advanced)
        val follow = compose.onNode(isToggleable() and hasText(text(R.string.android_settings_follow_devices)))
        follow.performScrollTo().assertIsOff().assertHeightIsAtLeast(48.dp)
        assertTrue(asked.isEmpty())
        val initial = follow.getUnclippedBoundsInRoot()
        follow.performClick()
        assertEquals(initial, follow.assertIsOn().getUnclippedBoundsInRoot())
        compose.onNodeWithText(text(R.string.settings_advanced_changed)).performClick()
        words(R.string.android_settings_no_changes).assertDoesNotExist()
        follow.assertIsOn().performClick()
        follow.assertDoesNotExist()
        words(R.string.android_settings_no_changes).assertExists()
        assertEquals(listOf("follow true", "follow false"), asked)
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun automaticControlFitsWithLargeText() {
        showSettings()
        open(R.string.settings_tab_advanced)
        val title = R.string.android_settings_follow_devices
        val detail = R.string.android_settings_follow_devices_sub
        words(detail).performScrollTo()
        for (id in listOf(title, detail)) {
            val layout = words(id).layout()
            assertTrue(!layout.hasVisualOverflow)
            assertEquals(text(id).length, layout.getLineEnd(layout.lineCount - 1))
        }
        compose.saveScreen("playback-advanced-de-320-200")
        compose.onNode(isToggleable() and hasText(text(title))).performScrollTo().performClick().assertIsOn()
    }

    @Test
    fun theArrowOfVolumeStandsBehindTheWordAndStaysWhenItIsSwitchedOff() {
        showSettings()
        open(R.string.settings_tab_general)
        fun cell() = compose.onNodeWithTag("volume-method", useUnmergedTree = true).getUnclippedBoundsInRoot()
        for ((mode, label) in listOf("track" to R.string.settings_audio_rg_track, "album" to R.string.settings_audio_rg_album)) {
            state = state.copy(config = PersistedAppConfig(replayGainMode = mode, lastEnabledReplayGainMode = mode))
            val on = cell()
            assertEquals(box(label).width.value, on.width.value, 1f)
            state = state.copy(config = PersistedAppConfig(replayGainMode = "off", lastEnabledReplayGainMode = mode))
            compose.onNodeWithText(text(R.string.settings_audio_rg_off), useUnmergedTree = true).assertExists()
            assertEquals(on, cell())
        }
    }

    /** The link and Retry stand in one place, one after the other. */
    @Test
    fun aDoubleTapDoesNotReachWhatCameToThatPlace() {
        state = app(playback(FfiEndlessSync.FAILED))
        showSettings()
        open(R.string.settings_tab_general)
        val retry = compose.onNode(hasText(text(R.string.android_common_retry)) and hasClickAction())
        retry.performScrollTo().performClick()
        state = app(playback())
        queueLink.performClick()
        words(R.string.android_settings_endless_batch).assertDoesNotExist()
        later()
        queueLink.performClick()
        words(R.string.android_settings_endless_batch).assertExists()
    }

    private fun later() {
        compose.mainClock.advanceTimeBy(600)
        ShadowSystemClock.advanceBy(Duration.ofMillis(600))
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

    /** With text below 130 percent no line stands empty. */
    private fun nothingMoves(size: String, noSpareRoom: Boolean = false) {
        showSettings()
        open(R.string.settings_tab_general)
        queueLink.performScrollTo()
        fun places() = listOf(
            box(R.string.settings_scope_account),
            box(R.string.android_settings_endless_title),
            box(R.string.android_settings_endless_feel),
            box(R.string.settings_language_label),
        )
        val first = places()
        val link = queueLink.getUnclippedBoundsInRoot()
        val sentence = box(R.string.settings_endless_continuation_description)
        if (noSpareRoom) {
            assertEquals("Sentence to link", 4f, (link.top - sentence.bottom).value, 1f)
            // 12 to the line, 12 from it.
            assertEquals("Link to variety", 25f, (first[2].top - link.bottom).value, 1.5f)
            val row = continuing.getUnclippedBoundsInRoot()
            assertEquals("The switch is centred on title and sentence", sentence.bottom.value, row.bottom.value, 1f)
        }
        for ((name, playback) in states) {
            state = state.copy(playback = playback)
            compose.waitForIdle()
            assertEquals(name, first, places())
            // Failed and unavailable may keep the first sentence only.
            val start = text(said[name] ?: R.string.settings_endless_continuation_description)
                .substringBefore(". ").removeSuffix(".")
            val words = compose.onAllNodes(hasText(start, substring = true), useUnmergedTree = true)
            val bottom = words[0].getUnclippedBoundsInRoot().bottom
            val retry = compose.onNode(hasText(text(R.string.android_common_retry)) and hasClickAction())
            val linked = queueLink.isDisplayedNow()
            if (linked) {
                assertEquals(name, link, queueLink.getUnclippedBoundsInRoot())
                assertTrue("$name: words on the link", bottom <= link.top + 1.dp)
            } else {
                assertTrue("$name keeps its link", name in listOf("failed", "unavailable", "conflict", "offline"))
                assertTrue("$name: words leave the box", bottom <= link.bottom)
            }
            if (name == "failed" || name == "unavailable") {
                assertTrue("$name: Retry takes the place of the link", !linked)
                val again = retry.getUnclippedBoundsInRoot()
                assertEquals(name, link.left.value, again.left.value, 1f)
                assertEquals(name, ((link.top + link.bottom) / 2).value, ((again.top + again.bottom) / 2).value, 1f)
                assertTrue("$name: words on Retry", bottom <= again.top + 1.dp)
            }
            if (noSpareRoom && name in listOf("current", "loading", "offline", "not-saved", "off")) {
                assertTrue("$name loses its link", linked)
            }
            assertNoWordIsCut(name)
            compose.saveScreen("playback-$name-$size")
        }
    }

    private fun SemanticsNodeInteraction.isDisplayedNow() =
        runCatching { fetchSemanticsNode() }.isSuccess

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
    fun nothingMovesWhateverBecomesOfTheAccount() = nothingMoves("en", noSpareRoom = true)

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesInEnglishOnANarrowPhone() = nothingMoves("en-320", noSpareRoom = true)

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesInGermanOnANarrowPhone() = nothingMoves("de-320", noSpareRoom = true)

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun nothingMovesInGerman() = nothingMoves("de-390", noSpareRoom = true)

    @Test
    @Config(qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun nothingMovesInFrenchOnANarrowPhone() = nothingMoves("fr-320", noSpareRoom = true)

    @Test
    @Config(qualifiers = "es-w320dp-h640dp-xhdpi")
    fun nothingMovesInSpanishOnANarrowPhone() = nothingMoves("es-320", noSpareRoom = true)

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nothingMovesInRussianOnANarrowPhone() = nothingMoves("ru-320", noSpareRoom = true)

    @Test
    @Config(qualifiers = "fr-w390dp-h844dp-xhdpi")
    fun nothingMovesInFrench() = nothingMoves("fr-390", noSpareRoom = true)

    @Test
    @Config(qualifiers = "es-w390dp-h844dp-xhdpi")
    fun nothingMovesInSpanish() = nothingMoves("es-390", noSpareRoom = true)

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun nothingMovesInRussian() = nothingMoves("ru-390", noSpareRoom = true)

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
        // Retry stands where the link stood.
        queueLink.assertDoesNotExist()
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
        later()
        mine.performClick()
        assertEquals(listOf("variety adventurous", "keep mine true"), asked)
        later()
        press(R.string.android_settings_endless_use_server)
        assertEquals("keep mine false", asked.last())
    }
}
