package org.soulbeet.app.ui

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.test.core.app.ApplicationProvider
import org.robolectric.Shadows.shadowOf
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DiscoveryHistoryState
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LinkDeviceView
import org.soulbeet.app.data.LinkPhase
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.LinkDeviceSheet
import org.soulbeet.app.ui.screens.ListeningHistory
import org.soulbeet.app.ui.screens.QueueSettings
import org.soulbeet.app.ui.screens.SettingsDetail
import org.soulbeet.app.ui.screens.SettingsLinkRow
import org.soulbeet.app.ui.screens.SettingsSheet
import org.soulbeet.app.ui.screens.SettingsToggle
import org.soulbeet.app.ui.screens.StorageLimit
import org.soulbeet.app.ui.screens.VolumeSettings
import org.soulbeet.app.ui.screens.VolumeSwitch
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiDiscoveryHistory
import java.time.Duration

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xxhdpi")
class SettingsSheetComposeTest {
    @get:Rule val composeRule = createComposeRule()

    private val policy = DiscoveryHistoryState(
        FfiDiscoveryHistory("https://music.test", "user", "session", false, 1L),
        loading = false,
    )

    /** The label of a page is its first line. */
    private fun assertScope(label: String) {
        composeRule.onNodeWithText(label).assertExists()
        composeRule.onNodeWithText(if (label == "This device") "Your account" else "This device").assertDoesNotExist()
    }

    private fun assertNoScopeHeadings() {
        composeRule.onNodeWithText("Your account").assertDoesNotExist()
        composeRule.onNodeWithText("This device").assertDoesNotExist()
    }

    private fun showSettings(
        writes: MutableList<String>,
        config: PersistedAppConfig = PersistedAppConfig(),
        over: @Composable () -> Unit = {},
        linkDeviceOpen: () -> Boolean = { false },
        state: AppUiState = AppUiState(config = config),
    ) {
        composeRule.setContent {
            SoulbeetTheme {
                SettingsSheet(
                    state = state,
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
                    discoveryMixSettings = {
                        SettingsToggle("Discovery mixes", null, true, { writes += "mixes" })
                    },
                    onOpenTasteAndWeather = {},
                    onSelectCacheQuota = { writes += "limit" },
                    onSelectDownloadFolder = { writes += "folder" },
                    onClearUnpinnedCache = { writes += "clear" },
                    onToggleAcceptShares = { writes += "sharing" },
                    onToggleWordTiming = { writes += "timing" },
                    onRetryLibraryPreferences = {},
                    onOpenShareHistory = {},
                    onOpenChangePassword = {},
                    linkDeviceOpen = linkDeviceOpen(),
                    onOpenLinkDevice = { writes += "link" },
                    onDismissChangePassword = {},
                    onSubmitChangePassword = { _, _ -> },
                    onTriggerSync = { writes += "sync" },
                    onDrainOutbox = { writes += "send" },
                    onSignOut = { writes += "disconnect" },
                )
                over()
            }
        }
    }

    private fun openAccount() {
        composeRule.onNode(hasSetTextAction()).performTextInput("link a dev")
        composeRule.onNodeWithText("Account").performScrollTo().performClick()
    }

    /** Disconnect lies where Cancel and Done of the sheet were. */
    @Test
    fun aSecondTapOnTheButtonThatClosedTheSheetDoesNotAskToDisconnect() {
        val linked = LinkDeviceView(LinkPhase.Linked("Living room TV"), lastsSecs = 90)
        val waiting = LinkDeviceView(LinkPhase.Creating)
        var link by mutableStateOf<LinkDeviceState?>(null)
        showSettings(
            mutableListOf(),
            over = {
                link?.let { LinkDeviceSheet(it, onClose = { link = null }, onAgain = {}, onCheck = {}) }
            },
            linkDeviceOpen = { link != null },
        )
        openAccount()
        val asks = composeRule.onNodeWithText("Disconnect from server?")
        for ((view, leave) in listOf(waiting to "Cancel", linked to "Done")) {
            composeRule.runOnIdle { link = LinkDeviceState("alice", "https://music.example.com", false, view) }
            composeRule.focusSheet()
            composeRule.mainClock.autoAdvance = false
            composeRule.onNode(hasText(leave) and hasClickAction()).performClick()
            composeRule.mainClock.advanceTimeByFrame()
            composeRule.runOnIdle { assertNotNull("$leave closes with a movement", link) }
            composeRule.mainClock.autoAdvance = true
            composeRule.waitUntil { link == null }
            val disconnect = composeRule.onNodeWithText("Disconnect from server").performScrollTo()
            disconnect.performClick()
            asks.assertDoesNotExist()
            ShadowSystemClock.advanceBy(Duration.ofMillis(501))
            disconnect.performClick()
            asks.assertExists()
            composeRule.onNodeWithText("Cancel").performClick()
        }
    }

    @Test
    fun alertsAllowedInAndroidShowOnceTheListenerIsBack() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val android = shadowOf(app.getSystemService(NotificationManager::class.java))
        android.setNotificationsEnabled(false)
        lateinit var lifecycle: LifecycleRegistry
        showSettings(
            mutableListOf(),
            over = { lifecycle = LocalLifecycleOwner.current.lifecycle as LifecycleRegistry },
            state = AppUiState(shareNotificationPreferenceLoaded = true),
        )
        composeRule.onNodeWithText("General").performScrollTo().performClick()
        val alerts = composeRule.onNode(isToggleable() and hasText("Shared music alerts"))
        alerts.performScrollTo().assertIsOff()
        composeRule.onNodeWithText("Open Android settings").assertExists()

        composeRule.runOnIdle { lifecycle.handleLifecycleEvent(Lifecycle.Event.ON_PAUSE) }
        android.setNotificationsEnabled(true)
        composeRule.runOnIdle { lifecycle.handleLifecycleEvent(Lifecycle.Event.ON_RESUME) }

        alerts.assertIsOn()
        composeRule.onNodeWithText("Open Android settings").assertDoesNotExist()
    }

    @Test
    fun linkingStaysInItsPlaceWhileOffline() {
        val writes = mutableListOf<String>()
        showSettings(writes, PersistedAppConfig(username = "alice", offlineOnly = true))
        openAccount()
        composeRule.onNodeWithText("Link a Device").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithText("Go online to make changes to your account.").assertExists()
        composeRule.runOnIdle { assertTrue(writes.isEmpty()) }
    }

    @Test
    fun theLettersOfALinkRowAreWhole() {
        val lines = listOf("Link a Device", "phone, computer or TV on its own line")
        composeRule.setContent {
            SoulbeetTheme {
                Column(Modifier.background(Color.Black)) {
                    SettingsLinkRow(lines[0], lines[1], onClick = {})
                    Text(lines[0], style = LocalSoulbeetTypography.current.body, color = LocalSoulbeetColors.current.textPrimary)
                    SettingsDetail(lines[1])
                }
            }
        }
        for (line in lines) {
            val (inRow, alone) = composeRule.onAllNodesWithText(line, useUnmergedTree = true).fetchSemanticsNodes()
                .map { composeRule.pixels(it.boundsInWindow) }
            assertArrayEquals(line, alone, inRow)
        }
    }

    private fun ComposeTestRule.pixels(area: Rect): IntArray = runOnIdle {
        val window = WindowInspector.getGlobalWindowViews().last()
        val picture = Bitmap.createBitmap(window.width, window.height, Bitmap.Config.ARGB_8888)
        window.draw(Canvas(picture))
        val (width, height) = area.width.toInt() to area.height.toInt()
        IntArray(width * height).also {
            picture.getPixels(it, 0, width, area.left.toInt(), area.top.toInt(), width, height)
        }
    }

    @Test
    fun navigationAndSearchOpenOneEditorWithoutWriting() {
        val writes = mutableListOf<String>()
        showSettings(writes)
        composeRule.onNodeWithText("Advanced").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        assertNoScopeHeadings()
        composeRule.onNodeWithText("Listening history").performScrollTo().performClick()
        assertNoScopeHeadings()
        composeRule.onNodeWithText("Include Discovery previews").assertIsOff()
        composeRule.onNodeWithText("linked services", substring = true).assertExists()
        composeRule.onNodeWithContentDescription("Back to Advanced").performClick()
        composeRule.onNodeWithContentDescription("Back to Settings").performClick()
        composeRule.onNode(hasSetTextAction()).performScrollTo().performTextInput("scrobble")
        composeRule.onNodeWithText("Listening history").performScrollTo().performClick()
        composeRule.onNodeWithText("Include Discovery previews").assertIsOff()
        composeRule.runOnIdle { assertTrue(writes.isEmpty()) }
    }

    @Test
    fun searchForLrclibOpensTheAccountChoiceWithoutOptingIn() {
        val writes = mutableListOf<String>()
        showSettings(writes, state = AppUiState(lrclibWordTiming = false))
        composeRule.onNode(hasSetTextAction()).performTextInput("lrclib")
        composeRule.onNodeWithText("My Library").performScrollTo().performClick()
        composeRule.onNodeWithText("Look up word timing").performScrollTo().assertIsOff()
        assertScope("Your account")
        assertTrue(writes.isEmpty())
    }

    @Test
    fun searchFindsAutomaticControlInAdvanced() {
        val writes = mutableListOf<String>()
        showSettings(writes)
        composeRule.onNode(hasSetTextAction()).performTextInput("other devices")
        composeRule.onNodeWithText("Advanced").performScrollTo().performClick()
        composeRule.onNodeWithText("Follow other devices").performScrollTo().assertIsOff()
        assertTrue(writes.isEmpty())
    }

    @Test
    fun mixSearchOpensDiscoveryAndKeepsTasteAndHistoryReachable() {
        val writes = mutableListOf<String>()
        showSettings(writes)
        composeRule.onNodeWithText("Discovery mixes").assertDoesNotExist()
        composeRule.onNode(hasSetTextAction()).performTextInput("playlist name")
        composeRule.onNodeWithText("Discovery").performScrollTo().performClick()
        composeRule.onNodeWithText("Discovery mixes").assertHeightIsAtLeast(48.dp)
        composeRule.onNodeWithText("Taste & Weather").performScrollTo().assertHeightIsAtLeast(48.dp)
        composeRule.onNodeWithText("Listening history").performScrollTo().performClick()
        composeRule.onNodeWithText("Include Discovery previews").assertIsOff()
        composeRule.onNodeWithContentDescription("Back to Discovery").performClick()
        composeRule.onNodeWithText("Discovery mixes").assertExists()
        composeRule.runOnIdle { assertTrue(writes.isEmpty()) }
    }

    @Test
    fun generalKeepsVolumeLanguageAndAndroidAutoUnderTheirScopes() {
        val writes = mutableListOf<String>()
        showSettings(writes)
        composeRule.onNodeWithText("General").performScrollTo().performClick()
        composeRule.onNodeWithText("This device").assertExists()
        composeRule.onNodeWithText("Your account").assertExists()
        composeRule.onNodeWithContentDescription("Volume method", substring = true).performScrollTo().performClick()
        assertScope("This device")
        composeRule.onNodeWithText("Song").assertIsSelected()
        composeRule.onNodeWithContentDescription("Back to General").performClick()
        composeRule.onNodeWithText("Queue and radio").performScrollTo().performClick()
        assertScope("Your account")
        composeRule.onNodeWithContentDescription("Back to General").performClick()
        composeRule.onNodeWithText("Display language").performScrollTo().assertExists()
        composeRule.onNodeWithText("Android Auto shortcut").performScrollTo().assertExists()
        composeRule.runOnIdle { assertTrue(writes.isEmpty()) }
    }

    @Test
    fun consentIsUnavailableUntilConfirmedAndDoesNotSaveWhileOffline() {
        var history by mutableStateOf(DiscoveryHistoryState())
        var offline by mutableStateOf(false)
        val edits = mutableListOf<Boolean>()
        val label = "Include Discovery previews"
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
    fun missingFolderPickerLeavesTheDownloadLocationAlone() {
        val writes = mutableListOf<String>()
        showSettings(writes)
        composeRule.onNodeWithText("My Library").performScrollTo().performClick()
        composeRule.onNodeWithText("Downloads").performScrollTo().performClick()
        composeRule.onNodeWithText("Choose folder").performScrollTo().tryWithoutFolderPicker()
        assertTrue(writes.isEmpty())
    }

    @Test
    fun emptyTemporaryStorageKeepsManualDownloadsOutOfCleanup() {
        val empty = FfiCacheStats(3072uL, 3072uL, 0uL, 1uL, 1uL, 0uL, 0uL, 4096uL)
        var stats by mutableStateOf(empty)
        var cleanups = 0
        composeRule.setContent {
            SoulbeetTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    StorageLimit(AppUiState(cacheStats = stats), false, {}, { cleanups++ })
                }
            }
        }
        composeRule.onNodeWithText("0 B temporary", substring = true).assertDoesNotExist()
        composeRule.onNodeWithText("Clear temporary music").assertIsNotEnabled()
        stats = empty.copy(totalAudioBytes = 4096uL, unpinnedAudioBytes = 1024uL)
        composeRule.onNodeWithText("Clear temporary music").performScrollTo().performClick()
        composeRule.runOnIdle { assertEquals(1, cleanups) }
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
        composeRule.onNodeWithText("Reset queue timing for your account?").assertExists()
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

    @Test
    fun searchFindsLinkADeviceAndTheRowNamesTheTv() {
        val writes = mutableListOf<String>()
        showSettings(writes)
        composeRule.onNode(hasSetTextAction()).performTextInput("link a dev")
        composeRule.onNodeWithText("Account").performScrollTo().performClick()
        composeRule.onNodeWithText("on a phone, computer or TV.", substring = true).performScrollTo().assertExists()
        composeRule.onNodeWithText("Link a Device").assertHeightIsAtLeast(48.dp).performClick()
        composeRule.runOnIdle { assertEquals(listOf("link"), writes) }
    }
}
