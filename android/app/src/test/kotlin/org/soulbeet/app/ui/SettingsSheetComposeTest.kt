package org.soulbeet.app.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DiscoveryHistoryState
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.ListeningHistory
import org.soulbeet.app.ui.screens.QueueSettings
import org.soulbeet.app.ui.screens.SettingsSheet
import org.soulbeet.app.ui.screens.StorageLimit
import org.soulbeet.app.ui.screens.VolumeSettings
import org.soulbeet.app.ui.screens.VolumeSwitch
import org.soulbeet.core.FfiDiscoveryHistory

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xxhdpi")
class SettingsSheetComposeTest {
    @get:Rule val composeRule = createComposeRule()

    private val policy = DiscoveryHistoryState(
        FfiDiscoveryHistory("https://music.test", "user", "session", false, 1L),
        loading = false,
    )

    @Test
    fun navigationAndSearchOpenOneEditorWithoutWriting() {
        val writes = mutableListOf<String>()
        composeRule.setContent {
            SoulbeetTheme {
                SettingsSheet(
                    state = AppUiState(),
                    onDismiss = { writes += "dismiss" },
                    onToggleOled = { writes += "oled" },
                    onSelectAutoSecondaryAction = { writes += "car" },
                    onSelectQualityProfile = { writes += "quality" },
                    onSelectReplayGainMode = { writes += "volume" },
                    onChangeReplayGainPreampDb = { writes += "adjustment" },
                    onResetEndlessTiming = { writes += "reset" },
                    onRetryEndless = { writes += "retry" },
                    onResolveEndless = { writes += "resolve" },
                    history = policy,
                    onChangeHistory = { writes += "history" },
                    onRetryHistory = { writes += "refresh" },
                    onOpenTasteAndWeather = {},
                    onSelectCacheQuota = { writes += "limit" },
                    onSelectDownloadFolder = { writes += "folder" },
                    onClearUnpinnedCache = { writes += "clear" },
                    onToggleAcceptShares = { writes += "sharing" },
                    onRetryAcceptShares = {},
                    onOpenShareHistory = {},
                    onOpenChangePassword = {},
                    onDismissChangePassword = {},
                    onSubmitChangePassword = { _, _ -> },
                    onTriggerSync = { writes += "sync" },
                    onDrainOutbox = { writes += "send" },
                    onSignOut = { writes += "disconnect" },
                )
            }
        }
        composeRule.onNodeWithText("Advanced").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        composeRule.onNodeWithText("Listening history").performScrollTo().performClick()
        composeRule.onNodeWithText("Include Discovery previews in listening history").assertIsOff()
        composeRule.onNodeWithContentDescription("Back to Advanced").performClick()
        composeRule.onNodeWithContentDescription("Back to Settings").performClick()
        composeRule.onNode(hasSetTextAction()).performScrollTo().performTextInput("scrobble")
        composeRule.onNodeWithText("Listening history").performScrollTo().performClick()
        composeRule.onNodeWithText("Include Discovery previews in listening history").assertIsOff()
        composeRule.runOnIdle { assertTrue(writes.isEmpty()) }
    }

    @Test
    fun consentIsUnavailableUntilConfirmedAndDoesNotSaveWhileOffline() {
        var history by mutableStateOf(DiscoveryHistoryState())
        var offline by mutableStateOf(false)
        val edits = mutableListOf<Boolean>()
        val label = "Include Discovery previews in listening history"
        composeRule.setContent {
            SoulbeetTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    ListeningHistory(history, offline, { edits += it }, {})
                }
            }
        }
        composeRule.onNodeWithText(label).assertDoesNotExist()
        history = DiscoveryHistoryState(loading = false)
        composeRule.onNodeWithText(label).assertDoesNotExist()
        offline = true
        history = policy
        composeRule.onNodeWithText(label).assertIsNotEnabled()
        offline = false
        history = policy.copy(saving = true)
        composeRule.onNodeWithText(label).assertIsNotEnabled()
        history = policy.copy(failed = true)
        composeRule.onNodeWithText(label).assertIsNotEnabled()
        composeRule.onNodeWithText("Retry").assertExists()
        history = policy
        composeRule.onNodeWithText(label).assertIsOff().performClick()
        composeRule.runOnIdle { assertEquals(listOf(true), edits) }
    }

    @Test
    fun enablingVolumeUsesRememberedMethodAndDisablingKeepsAdjustment() {
        val state = AppUiState(
            config = PersistedAppConfig(
                replayGainMode = "off",
                lastEnabledReplayGainMode = "album",
                replayGainPreampDb = 2.5f,
            ),
        )
        val changes = mutableListOf<String>()
        composeRule.setContent {
            SoulbeetTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    VolumeSwitch(state) { changes += it }
                    VolumeSettings(state, { changes += it }, { changes += "adjustment" })
                }
            }
        }
        composeRule.onNodeWithContentDescription("Volume adjustment").assertIsNotEnabled()
        composeRule.onNodeWithText("Keep volume consistent").assertIsOff().performClick()
        composeRule.runOnIdle { assertEquals(listOf("album"), changes) }
    }

    @Test
    fun loweringStorageRequiresConfirmationAndRaisingDoesNot() {
        val edits = mutableListOf<Long>()
        composeRule.setContent {
            SoulbeetTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    StorageLimit(
                        AppUiState(config = PersistedAppConfig(cacheMaxAudioBytes = 4L shl 30)),
                        false, { edits += it }, {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("4 GB").assertIsSelected()
        composeRule.onNodeWithText("2 GB").performClick()
        composeRule.onNodeWithText("Cancel").performClick()
        composeRule.runOnIdle { assertTrue(edits.isEmpty()) }
        composeRule.onNodeWithText("1 GB").performClick()
        composeRule.onNodeWithText("Save").performClick()
        composeRule.onNodeWithText("8 GB").performClick()
        composeRule.runOnIdle { assertEquals(listOf(1L shl 30, 8L shl 30), edits) }
    }

    @Test
    fun queueSlidersCommitIndependentlyAndResetOnlyAfterReview() {
        val edits = mutableListOf<String>()
        val initial = AppUiState()
        var state by mutableStateOf(initial.copy(playback = initial.playback.copy(endlessEnabled = true, endlessBatchSize = 9)))
        composeRule.setContent {
            SoulbeetTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    QueueSettings(
                        state,
                        { edits += "batch $it" },
                        { edits += "remaining $it" },
                        { edits += "previews" },
                        { edits += "timing" },
                    )
                }
            }
        }
        composeRule.onNodeWithContentDescription("Songs to add")
            .performSemanticsAction(SemanticsActions.SetProgress) { it(12f) }
        composeRule.onNodeWithContentDescription("Add when this many are left")
            .performSemanticsAction(SemanticsActions.SetProgress) { it(4f) }
        composeRule.onNodeWithText("Restore defaults").performScrollTo().performClick()
        composeRule.onNodeWithText("Cancel").performClick()
        composeRule.runOnIdle { assertEquals(listOf("batch 12", "remaining 4"), edits) }
        composeRule.onNodeWithText("Restore defaults").performClick()
        composeRule.onNodeWithText("Save").assertExists()
        state = state.copy(playback = state.playback.copy(endlessBatchSize = 16))
        composeRule.onNodeWithText("Save").assertDoesNotExist()
        composeRule.onNodeWithText("Restore defaults").performClick()
        composeRule.onNodeWithText("Save").performClick()
        composeRule.runOnIdle { assertEquals(listOf("batch 12", "remaining 4", "timing"), edits) }
    }
}
