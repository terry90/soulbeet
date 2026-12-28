package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.SystemClock
import android.view.View
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import java.io.File
import java.time.Duration
import java.time.Instant
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.playingSong
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.media.MediaPlaybackUiState

/** The full player around a decision. SOULBEET_SCREENSHOT_DIR saves each state. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class NowPlayingDecisionTest {
    @get:Rule val compose = createComposeRule()

    private val waiting = AppUiState(
        isBooting = false,
        playback = MediaPlaybackUiState(
            currentTrackId = "song-a",
            coverArtId = "drive",
            title = "Paper Lanterns",
            artist = "Static Harbor",
            album = "Glass Atlas",
            durationMs = 252_000L,
            isPlaying = true,
            playWhenReady = true,
            isPendingDiscovery = true,
            isOfflineCached = true,
            queueTrackIds = listOf("song-a", "song-b"),
        ),
        currentDiscoveryInfo = FfiDiscoveryTrack(
            id = "pick-a",
            songId = "song-a",
            artist = "Static Harbor",
            title = "Paper Lanterns",
            album = "Glass Atlas",
            folderPath = null,
            profileSlug = "fresh_picks",
            mixSlug = null,
            status = "pending",
            createdAt = null,
            expiresAt = Instant.now().plusSeconds(9 * 86_400 + 3_600).toString(),
            reasonJson = null,
            excludeFromCoreTaste = false,
            updatedAt = 1_700_000_000L,
        ),
    )
    private val state = mutableStateOf(waiting)
    private val asked = mutableListOf<String>()
    private val opened = mutableListOf<String>()
    private val pressed = mutableListOf<String>()
    private val decisions = SongDecisions { song, decision -> asked += "$decision ${song.trackId}" }

    private fun show(first: AppUiState = waiting) {
        state.value = first
        cachePlayerTestArtwork()
        compose.setContent {
            CompositionLocalProvider(LocalSongDecisions provides decisions) {
                SoulbeetTheme {
                    NowPlayingSheet(
                        state = state.value,
                        playbackPositionMs = MutableStateFlow(81_000L),
                        artAuthority = "test.art",
                        onDismiss = {},
                        onTogglePlayPause = { pressed += "pause" },
                        onRecover = {},
                        onSkipNext = { pressed += "next" },
                        onSkipPrevious = { pressed += "previous" },
                        onSeekTo = {},
                        onToggleShuffle = {},
                        onCycleRepeat = {},
                        onRate = { pressed += "$it stars" },
                        onAddToPlaylist = { opened += "playlist" },
                        onShareTrack = { opened += "share" },
                        onClickPlayingFrom = {},
                        onClickTitleOrAlbum = { opened += "album" },
                        onClickArtist = { opened += "artist" },
                        onToggleLyrics = {},
                        onFetchLyrics = {},
                        onOpenQueue = {},
                        onDismissQueue = {},
                        queueActions = QueueActions(),
                        onOpenConnect = {},
                        onSetRemoteVolume = {},
                        onToggleRemoteMute = {},
                    )
                }
            }
        }
        compose.waitForIdle()
    }

    private fun show(next: (AppUiState) -> AppUiState) {
        compose.runOnIdle { state.value = next(state.value) }
        compose.waitForIdle()
    }

    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        val all = WindowInspector.getGlobalWindowViews()
        // The page and what floats over it, as a notice.
        val windows = all.drop(all.indexOfLast { it.height == all.maxOf(View::getHeight) })
        val picture = Bitmap.createBitmap(windows[0].width, windows[0].height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread {
            for (window in windows) {
                val at = (window.layoutParams as WindowManager.LayoutParams).takeIf { window != windows[0] }
                window.draw(Canvas(picture).apply { translate((at?.x ?: 0).toFloat(), (at?.y ?: 0).toFloat()) })
            }
        }
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun place(at: Int) = compose.onNodeWithTag("Decision$at", useUnmergedTree = true)

    private fun passes(ms: Long) {
        ShadowSystemClock.advanceBy(Duration.ofMillis(ms))
        compose.mainClock.advanceTimeBy(ms)
        compose.waitForIdle()
    }

    /** Everything that must stand still, from the cover down to Play. */
    private fun places(): Map<String, DpRect> = buildMap {
        put("cover", compose.onNodeWithTag("NowPlayingCover", useUnmergedTree = true).getUnclippedBoundsInRoot())
        put("title", compose.onNodeWithText("Paper Lanterns", useUnmergedTree = true).getUnclippedBoundsInRoot())
        for (at in 0..2) put("place $at", place(at).getUnclippedBoundsInRoot())
        put("stars", compose.onNodeWithContentDescription("Rate 3 stars").getUnclippedBoundsInRoot())
        put("pause", compose.onNodeWithContentDescription("Pause").getUnclippedBoundsInRoot())
    }

    private fun kept(state: AppUiState) = state.copy(playback = state.playback.copy(isPendingDiscovery = false))

    @Test
    fun nothingMovesThroughADecision() {
        show()
        save("now-waiting")
        compose.onNodeWithContentDescription("Discovery · 9d left. Waiting for Keep or Drop").assertIsDisplayed()
        val before = places()
        val screen = 390.dp
        assertEquals("the left margin", 20f, before.getValue("place 0").left.value, 0.6f)
        assertEquals("the right margin", 20f, (screen - before.getValue("place 2").right).value, 0.6f)

        val song = checkNotNull(state.value.playingSong)
        place(2).performClick()
        compose.runOnIdle { assertEquals(listOf("KEEP song-a"), asked) }
        compose.runOnIdle { assertTrue(decisions.begin(song, SongDecision.KEEP)) }
        // The save reaches the screen first, and only then its time begins to run.
        compose.waitForIdle()
        // Endless animations only run while the test moves the clock itself.
        compose.mainClock.autoAdvance = false
        passes(1_100)
        place(2).assertIsNotEnabled()
        compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.ProgressBarRangeInfo).and(hasAnyAncestor(hasTestTag("Decision2"))), useUnmergedTree = true)
            .assertExists()
        save("now-saving")
        compose.mainClock.autoAdvance = true
        assertEquals(before, places())

        show(::kept)
        compose.runOnIdle { decisions.end(song) }
        compose.waitForIdle()
        save("now-kept")
        place(2).assertContentDescriptionEquals("Kept")
        assertEquals(before, places())
        compose.onNodeWithContentDescription("Discovery", substring = true).assertDoesNotExist()

        passes(2_200)
        show { it.copy(playback = it.playback.copy(userRating = 4)) }
        save("now-own")
        listOf("Remove", "Favorite", "Radio").forEachIndexed { at, word -> place(at).assertContentDescriptionEquals(word) }
        assertEquals(before, places())
    }

    private fun livingRoom(): AppUiState {
        val shown = buildPlaybackSnapshotFromState(
            waiting.playback, 81_000L, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF,
        )
        val tv = FfiConnectDevice("tv", "Living room", FfiDevicePlatform.ANDROID, true, 100L, shown)
        return waiting.copy(
            connectState = FfiConnectState(true, listOf(tv), tv.deviceId, mapOf(tv.deviceId to shown)),
            controlledDeviceId = tv.deviceId,
        )
    }

    @Test
    fun aSeasonalPickFromAnOlderRemoteHasNoKeepOrDropBeforeTrackDetailsArrive() {
        show(livingRoom().copy(
            remoteDiscoveryInfo = waiting.currentDiscoveryInfo!!.copy(
                profileSlug = "Seasonal:winter_holiday", mixSlug = "winter_holiday",
            ),
        ))
        save("remote-seasonal")
        compose.onNodeWithContentDescription("Keep").assertDoesNotExist()
        compose.onNodeWithContentDescription("Drop").assertDoesNotExist()
        assertTrue(state.value.playingSong?.isSeasonal == true)
    }

    @Test
    fun theButtonsWaitInTheirPlacesUntilTheOtherDeviceIsBack() {
        val there = livingRoom()
        val tv = there.controlledDevice!!
        show(there)
        save("now-remote")
        val before = places()
        (0..2).forEach { place(it).performClick() }
        compose.runOnIdle { assertEquals(listOf("DROP song-a", "FAVORITE_AND_KEEP song-a", "KEEP song-a"), asked) }

        show { it.copy(connectState = FfiConnectState(false, emptyList(), null, emptyMap()), awayDevice = tv) }
        save("now-remote-away")
        assertEquals(before, places())
        compose.onNodeWithText("Reconnecting to Living room…").assertIsDisplayed()
        for (at in 0..2) place(at).assertIsNotEnabled()
        for (name in listOf("Rate 3 stars", "Previous track", "Pause", "Next track")) {
            compose.onNodeWithContentDescription(name).assertIsNotEnabled().performClick()
        }
        (0..2).forEach { place(it).performClick() }
        compose.runOnIdle {
            assertEquals("each press is answered", listOf("3 stars", "previous", "pause", "next"), pressed)
            assertEquals(6, asked.size)
        }

        show { there.copy(droppedThere = "song-a") }
        save("now-remote-dropped")
        assertEquals(before, places())
        compose.onNodeWithContentDescription("Next track").assertIsEnabled()
        (0..2).forEach { place(it).performClick() }
        compose.onNodeWithContentDescription("Rate 3 stars").performClick()
        compose.runOnIdle { assertEquals("a song that leaves takes no press", 10, asked.size + pressed.size) }
    }

    @Test
    fun aRefusalPutsTheChoicesAndTheDaysLeftBackInTheirPlaces() {
        show()
        val before = places()
        show(::kept)
        compose.onNodeWithContentDescription("Discovery", substring = true).assertDoesNotExist()
        // Only the window in front tells a notice.
        compose.runOnUiThread { WindowInspector.getGlobalWindowViews().last().dispatchWindowFocusChanged(true) }
        val words = "Couldn’t keep “Paper Lanterns”: Something went wrong. Try again."
        show { waiting.copy(notice = UiNotice(words, isError = true)) }
        compose.onNodeWithText(words).assertIsDisplayed()
        passes(700)
        listOf("Drop", "Favorite &\u00a0keep", "Keep").forEachIndexed { at, word -> place(at).assertContentDescriptionEquals(word) }
        compose.onNodeWithContentDescription("Discovery · 9d left. Waiting for Keep or Drop").assertIsDisplayed()
        assertEquals(before, places())
        save("now-refused")
    }

    @Test
    fun aNoticeWithUndoLiesOverThePage() {
        show()
        val before = places()
        show { it.copy(undoNotice = UndoNotice("drop:pick-z", UndoMessage.Text(R.string.undo_dropped, "Moth Lantern"), SystemClock.elapsedRealtime() + 4_000)) }
        save("now-dropped")
        compose.onNodeWithText("Undo").assertIsDisplayed()
        assertEquals(before, places())
    }

    private fun openMore() {
        compose.onNodeWithContentDescription("More options", substring = true).performClick()
        compose.waitForIdle()
    }

    /** Its mix came from the server, and its row here is not synced yet. */
    @Test
    fun aSeasonalSongCanBeNeitherSharedNorPutInAPlaylist() {
        show(kept(waiting).let { it.copy(playback = it.playback.copy(isSeasonal = true), currentDiscoveryInfo = null) })
        openMore()
        save("now-menu-seasonal")
        compose.onNode(hasTextIn("Go to Album"), useUnmergedTree = true).assertExists()
        for (entry in listOf("Add to Playlist", "Share with Household")) {
            compose.onNode(hasTextIn(entry), useUnmergedTree = true).assertDoesNotExist()
        }
    }

    @Test
    fun aRemovedSongCanFinishButCannotBeRatedOrShared() {
        show(kept(waiting).copy(droppedHere = "song-a"))
        compose.onNodeWithContentDescription("Rate 3 stars").assertIsNotEnabled()
        compose.onNodeWithContentDescription("Next track").assertIsEnabled()
        openMore()
        for (entry in listOf("Add to Playlist", "Share with Household")) {
            compose.onNode(hasTextIn(entry), useUnmergedTree = true).assertDoesNotExist()
        }
    }

    @Test
    fun whatTheRowHasNoPlaceForIsBehindTheDots() {
        show(kept(waiting))
        for (entry in listOf("Add to Playlist", "Share with Household", "Go to Album", "Go to Artist")) {
            openMore()
            if (entry == "Go to Album") save("now-menu-own")
            compose.onNode(hasTextIn(entry), useUnmergedTree = true).performClick()
            compose.waitForIdle()
        }
        compose.runOnIdle { assertEquals(listOf("playlist", "share", "album", "artist"), opened) }
    }

    @Test
    fun theDotsNameTheSongAndSayWhereItIs() {
        show(kept(waiting))
        openMore()
        compose.onNode(hasTextIn("Static Harbor · On this device"), useUnmergedTree = true).assertIsDisplayed()
        val menu = listOf("Static Harbor · On this device", "Add to Playlist", "Share with Household", "Go to Album", "Go to Artist")
            .map { compose.onNode(hasTextIn(it), useUnmergedTree = true).getUnclippedBoundsInRoot().top.value }
        assertEquals("the same order as on the website", menu.sorted(), menu)
        show { it.copy(playback = it.playback.copy(isOfflineCached = false)) }
        compose.onNode(hasTextIn("Static Harbor · Not on this device"), useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun aSongThatWaitsIsNotOfferedForAPlaylistOrForSharing() {
        show()
        openMore()
        save("now-menu")
        compose.onNode(hasTextIn("Go to Artist"), useUnmergedTree = true).assertIsDisplayed()
        for (entry in listOf("Add to Playlist", "Share with Household")) {
            compose.onNode(hasTextIn(entry), useUnmergedTree = true).assertDoesNotExist()
        }
    }

    @Test
    fun theMarkOfASavedSongStandsBesideItsTitle() {
        show()
        val title = compose.onNodeWithText("Paper Lanterns", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val mark = compose.onNodeWithContentDescription("Available offline", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals("beside the title", 8f, (mark.left - title.right).value, 0.6f)
        assertEquals("on its line", ((title.top + title.bottom) / 2).value, ((mark.top + mark.bottom) / 2).value, 1f)
    }

    @Test
    fun theDotsCloseWhenTheSongChanges() {
        show()
        openMore()
        compose.onNode(hasTextIn("Go to Album"), useUnmergedTree = true).assertExists()
        show { it.copy(playback = it.playback.copy(currentTrackId = "song-b", title = "Moth Lantern")) }
        compose.onNode(hasTextIn("Go to Album"), useUnmergedTree = true).assertDoesNotExist()
        compose.runOnIdle { assertTrue("nothing was opened for another song", opened.isEmpty()) }
    }

    private fun hasTextIn(text: String): SemanticsMatcher =
        hasText(text, substring = true)
            .and(SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult))

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun longWordsStandBelowTheirButtonsOnANarrowPhone() {
        show()
        save("now-waiting-de-320")
        val pause = compose.onNodeWithContentDescription("Pause").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("Play stays above the edge: $pause", pause.bottom <= 640.dp)
        val shown = (0..2).map { place(it).getUnclippedBoundsInRoot() }
        assertEquals("three equal places", 1, shown.map { (it.right - it.left).value.toInt() }.distinct().size)
    }

    @Test
    @Config(sdk = [34], qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun theLongestLanguageFits() {
        show()
        fun assertWhole(state: String) {
            val shown = (0..2).map { place(it).assertIsDisplayed().getUnclippedBoundsInRoot() }
            assertEquals("$state: three equal places", 1, shown.map { (it.right - it.left).value.toInt() }.distinct().size)
            val words = compose.onAllNodes(
                SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult)
                    .and((0..2).map { hasAnyAncestor(hasTestTag("Decision$it")) }.reduce(SemanticsMatcher::or)),
                useUnmergedTree = true,
            )
            for (word in words.fetchSemanticsNodes()) {
                val laid = mutableListOf<TextLayoutResult>()
                word.config[SemanticsActions.GetTextLayoutResult].action!!.invoke(laid)
                val text = laid.single()
                assertFalse("$state: ${text.layoutInput.text} is cut", text.hasVisualOverflow || (0 until text.lineCount).any(text::isLineEllipsized))
            }
            assertEquals("$state: every place has its word", 3, words.fetchSemanticsNodes().size)
            val pause = compose.onNodeWithContentDescription("Пауза").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("$state: Pause stays above the edge: $pause", pause.bottom <= 844.dp)
        }
        assertWhole("waiting")
        save("now-waiting-ru")
        show(::kept)
        passes(700)
        assertWhole("own")
        save("now-own-ru")
    }
}
