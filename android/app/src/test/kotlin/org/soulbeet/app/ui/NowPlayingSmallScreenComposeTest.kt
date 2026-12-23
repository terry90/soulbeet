package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.MutableStateFlow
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
import org.soulbeet.app.UiNotice
import org.soulbeet.app.R
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.ConnectDevicesSheet
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.FailureAction
import org.soulbeet.media.MediaPlaybackUiState
import java.io.File

/**
 * The transport row (previous, play, next) must be on screen without a scroll on every screen
 * shape: tall phones, square phones (Unihertz Titan 2, Clicks-class) and large font scales.
 * Set SOULBEET_SCREENSHOT_DIR to also save a PNG of each case.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class NowPlayingSmallScreenComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val playingState = AppUiState(
        isBooting = false,
        playback = MediaPlaybackUiState(
            currentTrackId = "t-1",
            coverArtId = "drive",
            title = "Indifference",
            artist = "The Eggs Box Garage",
            album = "Live Sessions (2027 Remaster)",
            durationMs = 200_000L,
            isOfflineCached = true,
            queueTrackIds = listOf("t-1", "t-2", "t-3"),
        ),
    )

    private val seeks = mutableListOf<Long>()
    private var lyricRequests = 0
    private val recovered = mutableListOf<FailureAction>()

    private fun showPlayer(fontScale: Float, state: AppUiState = playingState) {
        // The player sheet is a window of its own that reads the system font scale, so set
        // the system value (as Settings > Display > Font size does), not LocalDensity.
        RuntimeEnvironment.setFontScale(fontScale)
        if (state.effectivePlayback.coverArtId == "drive") cachePlayerTestArtwork()
        composeRule.setContent {
            SoulbeetTheme {
                NowPlayingSheet(
                    state = state,
                    playbackPositionMs = MutableStateFlow(21_000L),
                    artAuthority = "test.art",
                    onDismiss = {},
                    onTogglePlayPause = {},
                    onRecover = { recovered += it },
                    onSkipNext = {},
                    onSkipPrevious = {},
                    onSeekTo = { seeks += it },
                    onToggleShuffle = {},
                    onCycleRepeat = {},
                    onRate = {},
                    onAddToPlaylist = {},
                    onShareTrack = {},
                    onClickPlayingFrom = {},
                    onClickTitleOrAlbum = {},
                    onClickArtist = {},
                    onToggleLyrics = {},
                    onFetchLyrics = { lyricRequests++ },
                    onOpenQueue = {},
                    onDismissQueue = {},
                    queueActions = QueueActions(),
                    onOpenConnect = {},
                    onClaimActiveDevice = {},
                    onSetRemoteVolume = {},
                    onToggleRemoteMute = {},
                )
            }
        }
        composeRule.waitForIdle()
    }

    private fun assertTransportOnScreen(case: String) {
        val root = composeRule.onAllNodes(isRoot()).onLast()
        val rootBounds = root.getBoundsInRoot()
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { dir -> saveTopWindow(File(dir), case) }
        for (label in listOf("Previous track", "Play", "Next track")) {
            val button = composeRule.onAllNodesWithContentDescription(label).onLast().assertIsDisplayed()
            val bounds = button.getUnclippedBoundsInRoot()
            assertTrue(
                "[$case] '$label' at ${bounds.top}..${bounds.bottom} is outside the screen ${rootBounds.top}..${rootBounds.bottom}",
                bounds.bottom > bounds.top && bounds.top >= rootBounds.top && bounds.bottom <= rootBounds.bottom,
            )
        }
    }

    /** Draws the top window (the player sheet is a window of its own) into a PNG. */
    private fun saveTopWindow(dir: File, case: String) {
        val view = WindowInspector.getGlobalWindowViews().last()
        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        composeRule.runOnUiThread { view.draw(Canvas(bitmap)) }
        dir.mkdirs()
        File(dir, "$case.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w400dp-h400dp-xhdpi")
    fun aLongNoticeLeavesTheQueueAndTransportReachable() {
        val message = "Could not connect to the music server. ".repeat(6).trim()
        showPlayer(1.5f, playingState.copy(notice = UiNotice(message, isError = true)))
        composeRule.focusSheet()
        for (label in listOf("Previous track", "Play", "Next track")) {
            assertFullyVisible(composeRule.onAllNodesWithContentDescription(label).onLast())
        }
        composeRule.onNodeWithText(message).assertIsDisplayed()
        val queue = composeRule.onNodeWithText("Queue").assertIsDisplayed()
        assertFullyVisible(queue)
        composeRule.assertNoticeAbove(queue, isError = true)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w594dp-h570dp-290dpi")
    fun titan2EliteWithLargeFontShowsTransport() {
        showPlayer(fontScale = 1.5f)
        assertTransportOnScreen("titan2-elite-font150")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w400dp-h400dp-xhdpi")
    fun smallSquarePhoneShowsTransport() {
        showPlayer(fontScale = 1.0f)
        assertTransportOnScreen("square-400-font100")
        assertFullyVisible(composeRule.onNodeWithContentDescription("Remove"))
        for (rating in 1..5) {
            assertFullyVisible(composeRule.onNodeWithContentDescription("Rate $rating stars"))
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w400dp-h400dp-xhdpi")
    fun smallSquarePhoneShowsTheChoicesOfANewSong() {
        showPlayer(1f, playingState.copy(playback = playingState.playback.copy(isPendingDiscovery = true)))
        assertTransportOnScreen("square-400-waiting")
        for (choice in listOf("Drop", "Favorite &\u00a0keep", "Keep")) {
            val target = composeRule.onNodeWithContentDescription(choice).assertIsDisplayed().getBoundsInRoot()
            assertTrue("$choice: $target", target.bottom - target.top >= 46.dp)
        }
        assertFullyVisible(composeRule.onNodeWithTag("NowPlayingCover", useUnmergedTree = true))
    }

    @Test
    @Config(sdk = [34], qualifiers = "w400dp-h400dp-xhdpi")
    fun smallSquarePhoneWithLargeFontShowsTransport() {
        showPlayer(fontScale = 1.3f)
        assertTransportOnScreen("square-400-font130")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w411dp-h860dp-xxhdpi")
    fun tallPhoneShowsTransport() {
        showPlayer(fontScale = 1.0f)
        assertTransportOnScreen("tall-411x860-font100")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w700dp-h780dp-xhdpi")
    fun openFoldableShowsTransport() {
        showPlayer(fontScale = 1.0f)
        assertTransportOnScreen("foldable-700x780-font100")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w800dp-h360dp-xxhdpi")
    fun phoneInLandscapeShowsTransport() {
        showPlayer(fontScale = 1.0f)
        assertTransportOnScreen("landscape-800x360-font100")
    }

    @Test
    @Config(sdk = [34])
    fun previewHintUsesOnlyTheMatchingPlay() {
        val play = FfiActiveDiscoveryPlay(
            playId = "current",
            songId = "t-1",
            discoveryTrackId = null,
            startedAtMs = 100L,
            expectedServer = "https://music.example",
            expectedUserId = "listener",
            generation = 3L,
            isPreview = true,
            listenedMs = 0uL,
            submitted = false,
        )
        val preview = playingState.playback.copy(isPendingDiscovery = true, activePlay = play)
        assertEquals(R.string.android_player_preview_can_count, preview.previewHintResource())
        assertEquals(R.string.android_player_preview_can_count, preview.copy(durationMs = 0L).previewHintResource())
        assertEquals(R.string.android_player_preview_can_count, preview.copy(durationMs = 30_000L).previewHintResource())
        assertEquals(R.string.android_player_preview_wont_count, preview.copy(durationMs = 29_999L).previewHintResource())
        assertEquals(
            R.string.android_player_preview_wont_count,
            preview.copy(activePlay = play.copy(generation = null)).previewHintResource(),
        )
        assertEquals(R.string.android_player_preview_cd, preview.copy(currentTrackId = "t-2").previewHintResource())
        assertEquals(R.string.android_player_preview_cd, preview.copy(activePlay = null).previewHintResource())
    }

    @Test
    @Config(sdk = [34], qualifiers = "w400dp-h400dp-xhdpi")
    fun smallSquareRetainsDiscoveryPreviewAndCover() {
        showPlayer(1.3f, playingState.copy(playback = playingState.playback.copy(isPendingDiscovery = true, coverArtId = null)))
        composeRule.onNodeWithText("I", useUnmergedTree = true).assertIsDisplayed()
        val badge = composeRule.onNodeWithContentDescription("Discovery. Waiting for Keep or Drop")
        assertTransportOnScreen("small-square-preview-badge")
        badge.assertIsDisplayed().performClick()
        val message = composeRule.onNodeWithText("Waiting for Keep or Drop", useUnmergedTree = true)
        val layouts = mutableListOf<TextLayoutResult>()
        message.assertIsDisplayed().fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult]
            .action!!.invoke(layouts)
        assertTrue("Preview explanation must fit", !layouts.single().hasVisualOverflow)
        val full = message.getUnclippedBoundsInRoot()
        val visible = message.getBoundsInRoot()
        assertEquals(full.bottom - full.top, visible.bottom - visible.top)
        assertTransportOnScreen("small-square-preview")
        val title = composeRule.onNodeWithText(playingState.playback.title, useUnmergedTree = true)
        assertFullyVisible(title)
        assertFullyVisible(composeRule.onNodeWithTag("NowPlayingCover", useUnmergedTree = true))
        assertTrue("Preview covers the song title", title.getBoundsInRoot().top >= visible.bottom)
        composeRule.onNodeWithText("Waiting for Keep or Drop").performClick()
        message.assertDoesNotExist()
        val end = composeRule.onNodeWithContentDescription("Rate 5 stars").performScrollTo()
        assertFullyVisible(end)
        assertTransportOnScreen("small-square-preview-actions")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w560dp-h450dp-xhdpi")
    fun squareAlbumRemainsReachableAtLargeFontSize() {
        showPlayer(1.5f)
        composeRule.onNodeWithText(playingState.playback.album).performScrollTo().assertIsDisplayed()
        assertTransportOnScreen("square-album")
        for (rating in 1..5) {
            assertFullyVisible(composeRule.onNodeWithContentDescription("Rate $rating stars"))
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w594dp-h570dp-290dpi")
    fun squareLyricsKeepArtistAndAlbumActions() {
        showPlayer(1.5f, playingState.copy(showLyricsPanel = true))
        composeRule.onNodeWithText(playingState.playback.artist).performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText(playingState.playback.album).performScrollTo().assertIsDisplayed()
        assertTransportOnScreen("square-lyrics")
    }

    private fun assertFullyVisible(node: SemanticsNodeInteraction) {
        val full = node.getUnclippedBoundsInRoot()
        val visible = node.assertIsDisplayed().getBoundsInRoot()
        assertTrue("Clipped control: $visible, expected $full", visible == full)
    }

    // Available space after the system bars and a one-sided camera cutout.
    @Test
    @Config(sdk = [34], qualifiers = "w530dp-h417dp-xhdpi")
    fun shortSquareShowsTheWholeRatingStrip() {
        showPlayer(1f)
        for (rating in 1..5) {
            assertFullyVisible(composeRule.onNodeWithContentDescription("Rate $rating stars"))
        }
        assertTransportOnScreen("square-with-insets")
    }

    // A 320 × 560 phone with a 48 dp cutout and a 24 dp gesture bar.
    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h488dp-xhdpi")
    fun narrowPortraitKeepsAllFiveRatingsAboveTransport() {
        showPlayer(1f)
        assertTransportOnScreen("short-portrait")
        for (rating in 1..5) {
            assertFullyVisible(composeRule.onNodeWithContentDescription("Rate $rating stars"))
        }
        assertFullyVisible(composeRule.onNodeWithTag("NowPlayingCover", useUnmergedTree = true))
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h488dp-xhdpi")
    fun narrowRemotePortraitKeepsTimestampsAndVolumeVisible() {
        checkRemotePlayer("short-portrait", playingState.playback)
        assertFullyVisible(composeRule.onNodeWithText("00:21"))
        assertFullyVisible(composeRule.onNodeWithText("03:20"))
        assertFullyVisible(composeRule.onNodeWithTag("RemoteVolumeRow"))
        assertFullyVisible(composeRule.onNodeWithContentDescription("Rate 5 stars").performScrollTo())
        assertTransportOnScreen("remote-short-portrait-actions")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w400dp-h352dp-xhdpi")
    fun smallSquareWithSystemBarsKeepsTimestampsVisibleAtLargeFontSize() {
        showPlayer(1.5f)
        assertFullyVisible(composeRule.onNodeWithText("00:21"))
        assertFullyVisible(composeRule.onNodeWithText("03:20"))
        assertTransportOnScreen("small-square-with-insets")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w770dp-h272dp-xhdpi")
    fun shortLandscapeShowsAlbumAndTimestampsTogether() {
        showPlayer(1f)
        assertFullyVisible(composeRule.onNodeWithText(playingState.playback.album))
        assertFullyVisible(composeRule.onNodeWithText("00:21"))
        assertFullyVisible(composeRule.onNodeWithText("03:20"))
        assertTransportOnScreen("landscape-with-insets")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w770dp-h272dp-xhdpi")
    fun shortLandscapeKeepsTimeAndControlsTogetherAtLargeFontSize() {
        showPlayer(1.5f)
        assertFullyVisible(composeRule.onNodeWithText(playingState.playback.title))
        assertFullyVisible(composeRule.onNodeWithText("00:21"))
        assertFullyVisible(composeRule.onNodeWithText("03:20"))
        assertTransportOnScreen("landscape-with-insets-large-font")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w560dp-h260dp-xhdpi")
    fun landscapeLyricsRetryIsReachableAtLargeFontSize() {
        showPlayer(
            1.5f,
            playingState.copy(
                showLyricsPanel = true,
                lyricsFetched = true,
                lyricsError = "We couldn’t find the lyrics for this song. Check your connection and try again.",
            ),
        )
        assertTransportOnScreen("landscape-lyrics-retry")
        assertFullyVisible(composeRule.onNodeWithText("We couldn’t find", substring = true))
        val action = composeRule.onNodeWithTag("LyricsAction").performScrollTo()
        assertFullyVisible(action)
        action.performClick()
        composeRule.runOnIdle { assertEquals(1, lyricRequests) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w560dp-h260dp-xhdpi")
    fun landscapeLyricsLoadingStaysVisible() {
        // Capture the spinner mid-turn. The automatic clock cancels infinite animations.
        composeRule.mainClock.autoAdvance = false
        showPlayer(1.5f, playingState.copy(showLyricsPanel = true, isFetchingLyrics = true))
        composeRule.mainClock.advanceTimeBy(416)
        composeRule.mainClock.autoAdvance = true
        composeRule.onNodeWithTag("LyricsAction").assertDoesNotExist()
        assertTransportOnScreen("landscape-lyrics-loading")
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
    fun connectActionsMatchOnAPhone() {
        checkConnectActions("connect-phone", 1f, stacked = false)
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun connectActionsFitLongLabelsAtLargeFontSize() {
        checkConnectActions("connect-narrow-font150", 1.5f, stacked = true)
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun connectActionsMatchWhenThePhoneActionWraps() {
        checkConnectActions("connect-narrow-font200", 2f, stacked = true)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w560dp-h260dp-xhdpi")
    fun connectActionsRemainReachableInLandscape() {
        checkConnectActions("connect-landscape", 1.5f, stacked = false)
    }

    private fun assertLabelFits(label: String) {
        val text = composeRule.onNodeWithText(label, useUnmergedTree = true)
        assertFullyVisible(text)
        val layouts = mutableListOf<TextLayoutResult>()
        text.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!.invoke(layouts)
        val layout = layouts.single()
        assertEquals(1, layout.lineCount)
        assertTrue(
            "$label should fit",
            !layout.isLineEllipsized(0) && !layout.didOverflowHeight &&
                layout.getLineRight(0) - layout.getLineLeft(0) <= layout.size.width + 1f,
        )
    }

    private fun checkConnectActions(case: String, scale: Float, stacked: Boolean) {
        RuntimeEnvironment.setFontScale(scale)
        val context = RuntimeEnvironment.getApplication()
        val controlLabel = context.getString(R.string.android_connect_action_control)
        val transferLabel = context.getString(R.string.android_connect_action_transfer)
        val phone = FfiConnectDevice("phone", "Pixel", FfiDevicePlatform.ANDROID, true, 1L, null)
        val desk = FfiConnectDevice("desk", "Studio PC", FfiDevicePlatform.DESKTOP, false, 1L, null)
        val state = playingState.copy(
            config = playingState.config.copy(deviceId = phone.deviceId),
            connectState = FfiConnectState(true, listOf(phone, desk), phone.deviceId, emptyMap()),
        )
        val current = mutableStateOf(state)
        val actions = mutableListOf<String>()
        composeRule.setContent {
            SoulbeetTheme {
                ConnectDevicesSheet(
                    state = current.value,
                    onDismiss = {},
                    onReconnect = {},
                    onControlRemote = { actions += "control $it" },
                    onUseLocal = {},
                    onClaimActive = {},
                    onTransferTo = { actions += "transfer $it" },
                    onRenameDevice = {},
                )
            }
        }
        val control = composeRule.onNodeWithText(controlLabel)
        val transfer = composeRule.onNodeWithText(transferLabel)
        val list = composeRule.onNode(hasScrollToIndexAction())
        list.performScrollToNode(hasText("Pixel"))
        assertLabelFits("Pixel")
        list.performScrollToNode(hasText(transferLabel))
        assertLabelFits(controlLabel)
        assertLabelFits(transferLabel)
        control.assertTouchHeightIsEqualTo(48.dp)
        transfer.assertTouchHeightIsEqualTo(48.dp)
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { saveTopWindow(File(it), case) }
        assertEquals(control.fetchSemanticsNode().size, transfer.fetchSemanticsNode().size)
        val first = control.getBoundsInRoot()
        val second = transfer.getBoundsInRoot()
        if (stacked) {
            assertEquals(first.left, second.left)
            assertTrue(first.bottom <= second.top)
        } else {
            assertEquals(first.top, second.top)
            assertEquals(8.dp, second.left - first.right)
        }
        control.performClick()
        composeRule.runOnIdle { current.value = state.copy(controlledDeviceId = desk.deviceId) }
        val useLocal = context.getString(R.string.android_connect_use_local)
        val playHere = context.getString(R.string.android_connect_play_phone)
        assertLabelFits(useLocal)
        assertEquals(
            composeRule.onNodeWithText(playHere).fetchSemanticsNode().size,
            composeRule.onNodeWithText(useLocal).fetchSemanticsNode().size,
        )
        composeRule.onNodeWithContentDescription(context.getString(R.string.android_common_close))
            .assertIsDisplayed().assertHeightIsEqualTo(48.dp)
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { saveTopWindow(File(it), "$case-controlled") }
        val badge = context.getString(R.string.android_connect_badge_controlling)
        list.performScrollToNode(hasText(badge))
        composeRule.onNodeWithText(badge).assertIsDisplayed()
        control.assertDoesNotExist()
        transfer.assertDoesNotExist()
        composeRule.runOnIdle { current.value = state.copy(playback = MediaPlaybackUiState()) }
        list.performScrollToNode(hasText(controlLabel))
        control.assertIsDisplayed()
        transfer.assertDoesNotExist()
        composeRule.runOnIdle { current.value = state }
        list.performScrollToNode(hasText(transferLabel))
        transfer.performClick()
        composeRule.runOnIdle { assertEquals(listOf("control desk", "transfer desk"), actions) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w800dp-h320dp-xhdpi")
    fun landscapeDevicePickerShowsReconnectWithoutDraggingTheSheet() {
        RuntimeEnvironment.setFontScale(1.5f)
        val error = "Could not reach this device"
        val current = mutableStateOf(playingState)
        var requests = 0
        composeRule.setContent {
            SoulbeetTheme {
                ConnectDevicesSheet(
                    state = current.value,
                    onDismiss = {},
                    onReconnect = { requests++ },
                    onControlRemote = {},
                    onUseLocal = {},
                    onClaimActive = {},
                    onTransferTo = {},
                    onRenameDevice = {},
                )
            }
        }
        val reconnect = composeRule.onNodeWithText("Reconnect")
        assertFullyVisible(reconnect)
        val before = reconnect.getBoundsInRoot()
        composeRule.focusSheet()
        composeRule.runOnIdle { current.value = playingState.copy(notice = UiNotice(error, isError = true)) }
        composeRule.onNodeWithText(error).assertIsDisplayed()
        assertEquals(before, reconnect.getBoundsInRoot())
        reconnect.performClick()
        composeRule.runOnIdle { assertEquals(1, requests) }
    }

    private fun checkRemotePlayer(case: String, playback: MediaPlaybackUiState, name: String = "Studio PC", scale: Float = 1f) {
        val snapshot = buildPlaybackSnapshotFromState(
            playback, 21_000L, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF,
        ).copy(coverArtId = playback.coverArtId.orEmpty())
        val device = FfiConnectDevice("desk", name, FfiDevicePlatform.DESKTOP, true, 100L, snapshot)
        showPlayer(
            scale,
            playingState.copy(
                connectState = FfiConnectState(true, listOf(device), "desk", mapOf("desk" to snapshot)),
                controlledDeviceId = "desk",
            ),
        )
        val description = if (playback.isPlaying) "Listening on $name" else "Controlling $name"
        composeRule.onNodeWithContentDescription(description).assertIsDisplayed()
        composeRule.onNodeWithText(name, ignoreCase = true, useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithText("Devices").assertIsDisplayed()
        composeRule.onNodeWithText("Play here").assertIsDisplayed()
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { saveTopWindow(File(it), "remote-$case") }
        if (playback.currentTrackId == null) {
            composeRule.onNodeWithText("FLAC").assertDoesNotExist()
            composeRule.onNodeWithText("00:00").assertDoesNotExist()
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
    fun remotePlayerShowsTheDeviceAlongsidePlayHere() {
        checkRemotePlayer("playing", playingState.playback.copy(isPlaying = true))
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
    fun pausedRemotePlayerKeepsTheDeviceVisible() {
        checkRemotePlayer("paused", playingState.playback)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
    fun idleRemotePlayerKeepsTheDeviceVisible() {
        checkRemotePlayer("idle", MediaPlaybackUiState())
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun longDeviceNameLeavesRoomForPlayHere() {
        checkRemotePlayer("long-name", playingState.playback, "Recording studio in the upstairs bedroom", 1.5f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w800dp-h260dp-xhdpi")
    fun remoteLandscapeKeepsSeekAndVolumeReachableWithTransportPinned() {
        val snapshot = buildPlaybackSnapshotFromState(
            playingState.playback, 21_000L, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF,
        ).copy(coverArtId = "")
        val device = FfiConnectDevice("desk", "Desk", FfiDevicePlatform.DESKTOP, true, 100L, snapshot)
        showPlayer(
            1f,
            playingState.copy(
                connectState = FfiConnectState(true, listOf(device), "desk", mapOf("desk" to snapshot)),
                controlledDeviceId = "desk",
            ),
        )
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { saveTopWindow(File(it), "remote-landscape-device") }
        val sliders = composeRule.onAllNodes(
            SemanticsMatcher.keyIsDefined(SemanticsProperties.ProgressBarRangeInfo),
            useUnmergedTree = true,
        )
        assertEquals(2, sliders.fetchSemanticsNodes().size)
        val seek = sliders.onFirst().performScrollTo().assertIsDisplayed()
        seek.performTouchInput { swipe(percentOffset(0.25f, 0.5f), percentOffset(0.75f, 0.5f)) }
        composeRule.runOnIdle { assertTrue(seeks.singleOrNull()?.let { it in 130_000L..170_000L } == true) }
        val volume = composeRule.onNodeWithTag("RemoteVolumeRow").performScrollTo()
        assertFullyVisible(volume)
        sliders.onLast().assertIsDisplayed()
        assertTransportOnScreen("remote-landscape")
    }
}
