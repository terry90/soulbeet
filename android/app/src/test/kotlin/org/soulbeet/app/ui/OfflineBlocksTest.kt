package org.soulbeet.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.AskedOfImports
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.OfflineChange
import org.soulbeet.app.data.OfflineChange.Step
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DiscoverScreen
import org.soulbeet.app.ui.screens.TransfersSheet
import java.time.Duration

/** SOULBEET_SCREENSHOT_DIR saves what each of them shows. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class OfflineBlocksTest {
    @get:Rule
    val compose = createComposeRule()

    private val online = AppUiState()
    private val offline = online.copy(config = online.config.copy(offlineOnly = true))
    private val state = mutableStateOf(online)
    private val vibe = mutableStateOf(VibeStudioUiState())
    private val asked = mutableListOf<String>()

    private fun change(to: AppUiState) {
        state.value = to
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        compose.waitForIdle()
    }

    private fun goOnline(): SemanticsNodeInteraction = compose.onNodeWithText("Go online")

    @Test
    fun transfersSaysWhyItIsEmptyAndTheWayBackIsThere() {
        state.value = offline
        compose.setContent {
            SoulbeetTheme {
                TransfersSheet(
                    state = state.value, onDismiss = {}, onCheckLibrary = {}, onStopTransfers = {}, onClearHistory = {},
                    onDismissTransfers = {}, onReviewDiscard = { _, _ -> }, onCheckDiscardAgain = {},
                    onConfirmDiscard = {}, onCloseDiscardReview = {}, onFindMatches = {},
                    onCloseMatchPicker = {}, onEditMatchDraft = { _, _ -> }, onResolveImportChoice = { _, _ -> },
                    importActions = AskedOfImports(mutableListOf()), onDiagnose = { Result.failure(IllegalStateException()) },
                    onGoOnline = { asked += "go online" },
                )
            }
        }
        compose.onNodeWithText("Offline only").assertIsDisplayed()
        compose.saveScreen("transfers-offline")
        goOnline().assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("go online"), asked)

        val line = compose.onNodeWithText("Offline only")
        val before = line.getUnclippedBoundsInRoot()
        change(offline.copy(offlineChange = OfflineChange(false, Step.CONNECTING)))
        assertEquals("nothing moves while it connects", before, line.getUnclippedBoundsInRoot())
        compose.onNodeWithText("Connecting...").performClick()
        assertEquals("one press is enough", listOf("go online"), asked)
    }

    @Test
    fun discoverHasNoRefreshWhileTheModeIsOnAndItsTitleStays() {
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                    DiscoverScreen(
                        state = state.value, artAuthority = "test.art", bottomContentPadding = PaddingValues(),
                        onOpenMix = {}, onPlayMix = {}, onStartMix = {}, onRefreshDiscover = { asked += "refresh" },
                        onPreviewTriageCard = {}, onOpenCultureEditor = {}, onDismissCultureEditor = {},
                        onSaveCultureProfile = { _, _, _ -> }, onRetryCultureProfile = {}, onOpenAllMoments = {},
                        onDismissAllMoments = {}, onOpenTimeCapsules = {}, onDismissTimeCapsules = {},
                        onLoadInlineMixPreview = {}, onPlayMixTrackAt = { _, _, _ -> }, onAddToPlaylist = {},
                        onShareTrack = {}, onDismissNotice = {}, liveWeatherLocationEnabled = false,
                        onToggleLiveWeatherLocation = {}, onShowMessage = {},
                        onGoOnline = { asked += "go online" }, vibeState = vibe.value,
                    )
                }
            }
        }
        val refresh = compose.onNodeWithContentDescription("Refresh Discover")
        val places = listOf("For You", "Living Mixes", "Your Sound").map { compose.onNodeWithText(it) }
        refresh.assertIsDisplayed()
        val before = places.map { it.getUnclippedBoundsInRoot() }

        // The last good result may be less than a minute old when a different device revokes access.
        change(online.copy(needsSignIn = true, lastDiscoveryUpdatedMs = System.currentTimeMillis()))
        compose.saveScreen("discover-refused")
        compose.onNodeWithText("Updated just now").assertDoesNotExist()
        compose.onNodeWithText("Offline cache").assertIsDisplayed()

        change(offline)
        refresh.assertDoesNotExist()
        assertEquals(before, places.map { it.getUnclippedBoundsInRoot() })
        compose.saveScreen("discover-offline")

        for ((name, mode) in listOf("mixes" to DiscoverStudioMode.LIVING_MIXES, "sound" to DiscoverStudioMode.YOUR_SOUND)) {
            vibe.value = vibe.value.copy(discoverMode = mode)
            change(offline)
            asked.clear()
            compose.saveScreen("discover-$name-offline")
            goOnline().assertHeightIsAtLeast(48.dp).performClick()
            assertEquals(name, listOf("go online"), asked)
        }
    }
}
