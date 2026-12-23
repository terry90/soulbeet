package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.SystemClock
import android.view.inspector.WindowInspector
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.data.LyricLine
import org.soulbeet.app.data.TrackLyricsData
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.media.MediaPlaybackUiState

/** Where the parts of the full player stand, on every shape of screen. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class NowPlayingPlacesTest {
    @get:Rule val compose = createComposeRule()

    private val state = mutableStateOf(
        AppUiState(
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
                queueTrackIds = listOf("song-a", "song-b"),
            ),
            lyricsData = TrackLyricsData(
                synced = true,
                lines = List(24) { LyricLine(it * 9_000L, "Line ${it + 1} of the song") },
            ),
        ),
    )

    private fun show() {
        cachePlayerTestArtwork()
        compose.setContent {
            CompositionLocalProvider(LocalSongDecisions provides SongDecisions { _, _ -> }) {
                SoulbeetTheme {
                    NowPlayingSheet(
                        state = state.value,
                        playbackPositionMs = MutableStateFlow(10_000L),
                        artAuthority = "test.art",
                        onDismiss = {}, onTogglePlayPause = {}, onRecover = {}, onSkipNext = {}, onSkipPrevious = {},
                        onSeekTo = {}, onToggleShuffle = {}, onCycleRepeat = {}, onRate = {}, onAddToPlaylist = {},
                        onShareTrack = {}, onClickPlayingFrom = {}, onClickTitleOrAlbum = {}, onClickArtist = {},
                        onToggleLyrics = {}, onFetchLyrics = {}, onOpenQueue = {}, onDismissQueue = {},
                        queueActions = QueueActions(), onOpenConnect = {}, onClaimActiveDevice = {},
                        onSetRemoteVolume = {}, onToggleRemoteMute = {},
                    )
                }
            }
        }
        compose.waitForIdle()
    }

    private fun change(next: (AppUiState) -> AppUiState) {
        compose.runOnIdle { state.value = next(state.value) }
        compose.waitForIdle()
    }

    private fun lyrics(shown: Boolean) = change { it.copy(showLyricsPanel = shown) }

    private fun own() = change { it.copy(playback = it.playback.copy(isPendingDiscovery = false)) }

    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        val view = WindowInspector.getGlobalWindowViews().last()
        val picture = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(Canvas(picture)) }
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun tagged(tag: String) = compose.onNodeWithTag(tag, useUnmergedTree = true)
    private fun SemanticsNodeInteraction.box() = getUnclippedBoundsInRoot()
    private fun title() = compose.onNodeWithText("Paper Lanterns", useUnmergedTree = true).box()
    private fun choice() = compose.onNodeWithContentDescription("Discovery", substring = true).box()
    private fun pause() = compose.onNodeWithContentDescription("Pause").assertIsDisplayed().box()
    private val DpRect.middle: Dp get() = (top + bottom) / 2

    private fun lyricsTakeTheBoxOfTheCover(name: String) {
        show()
        val cover = tagged("NowPlayingCover").box()
        // The days left stand in the middle of a box, so half a pixel may go to the other side.
        val lower = { listOf(title(), tagged("Decision0").box(), tagged("SeekRail").box(), pause(), choice().top) }
        val below = lower()
        lyrics(true)
        save("now-lyrics-$name")
        tagged("NowPlayingCover").assertDoesNotExist()
        val words = tagged("NowPlayingLyrics").box()
        assertEquals("the top of the cover", cover.top.value, words.top.value, 0.6f)
        assertEquals("the height of the cover", cover.height.value, words.height.value, 0.6f)
        assertEquals("nothing else moves", below, lower())
        val line = compose.onNodeWithText("Line 2 of the song", useUnmergedTree = true).assertIsDisplayed().box()
        assertEquals("the words begin on the margin", 20f, line.left.value, 0.6f)
        assertTrue("the line that is sung stands inside: $line in $words", line.top >= words.top && line.bottom <= words.bottom - 12.dp)
        lyrics(false)
        assertEquals("the cover comes back", cover, tagged("NowPlayingCover").box())
    }

    @Test
    fun lyricsTakeTheBoxOfTheCoverOnAPhone() = lyricsTakeTheBoxOfTheCover("phone")

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h568dp-xhdpi")
    fun lyricsTakeTheBoxOfTheCoverOnASmallPhone() = lyricsTakeTheBoxOfTheCover("small")

    @Test
    @Config(sdk = [34], qualifiers = "en-w800dp-h360dp-land-xhdpi")
    fun lyricsTakeTheBoxOfTheCoverOnItsSide() = lyricsTakeTheBoxOfTheCover("landscape")

    /** The cover beside the title is too small for lines, so they lie under both. */
    private fun lyricsLieUnderTheSong(name: String) {
        show()
        val still = { listOf(tagged("NowPlayingCover").box(), title(), choice(), pause()) }
        val before = still()
        lyrics(true)
        save("now-lyrics-$name")
        assertEquals("cover, title, days left and Play stay", before, still())
        val words = tagged("NowPlayingLyrics").box()
        assertEquals(20f, words.left.value, 0.6f)
        assertTrue("under the song: $words", words.top >= title().bottom && words.top >= choice().bottom)
        assertTrue("above the buttons that stay: $words", words.bottom <= pause().top)
        assertTrue("room for two lines: $words", words.height >= 96.dp)
        compose.onNodeWithText("Line 2 of the song", useUnmergedTree = true).assertIsDisplayed()
        for (at in 0..2) tagged("Decision$at").assertIsNotDisplayed()
        lyrics(false)
        assertEquals(before, still())
        for (at in 0..2) tagged("Decision$at").assertIsDisplayed()
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w400dp-h400dp-xhdpi")
    fun lyricsLieUnderTheSongOnASquarePhone() = lyricsLieUnderTheSong("square")

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h488dp-xhdpi")
    fun lyricsLieUnderTheSongOnALowPhone() = lyricsLieUnderTheSong("low")

    private fun assertOnTheMargins(name: String, width: Dp) {
        show()
        for (song in listOf("waiting", "own")) {
            if (song == "own") own()
            val rail = tagged("SeekRail").box()
            assertEquals("$name, $song: the seek line begins", 20f, rail.left.value, 0.6f)
            assertEquals("$name, $song: the seek line ends", 20f, (width - rail.right).value, 0.6f)
        }
    }

    @Test
    fun theSeekLineRunsFromMarginToMargin() {
        assertOnTheMargins("phone", 390.dp)
        val rail = tagged("SeekRail").box()
        val time = compose.onNodeWithText("00:10").box()
        assertEquals("the times stand 24 under the line", 24f, (time.middle - rail.middle).value, 1f)
        val buttons = tagged("Decision0").box()
        val stars = compose.onNodeWithContentDescription("Rate 3 stars").box()
        // A pill is 36 high in a target of 48.
        val above = stars.middle - (buttons.bottom - 6.dp)
        val under = pause().top - stars.middle
        assertEquals("the stars stand even between the rows: $above and $under", above.value, under.value, 4f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w400dp-h400dp-xhdpi")
    fun theSmallCoverBeginsOnTheMargin() {
        assertOnTheMargins("square", 400.dp)
        val cover = tagged("NowPlayingCover").box()
        assertEquals(20f, cover.left.value, 0.6f)
        assertEquals("the title stands 16 beside it", 16f, (title().left - cover.right).value, 0.6f)
    }

    private fun drop() = change {
        val end = SystemClock.elapsedRealtime() + 4_000
        it.copy(undoNotice = UndoNotice("drop:pick-z", UndoMessage.Text(R.string.undo_dropped, "Moth Lantern"), end))
    }

    private fun notice(): DpRect {
        val undo = compose.onNodeWithText("Undo").assertIsDisplayed().box()
        val words = compose.onNodeWithText("Moth Lantern", substring = true, useUnmergedTree = true).box()
        return DpRect(words.left - 16.dp, minOf(undo.top, words.top), undo.right, maxOf(undo.bottom, words.bottom))
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w700dp-h780dp-xhdpi")
    fun undoIsAtMost448WideAndCentred() {
        show()
        drop()
        save("now-dropped-wide")
        val notice = notice()
        assertEquals("$notice", 448f, notice.width.value, 1.6f)
        assertEquals("$notice", notice.left.value, (700.dp - notice.right).value, 1.6f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w800dp-h360dp-land-xhdpi")
    fun undoLeavesTheNextSongReadableOnItsSide() {
        show()
        drop()
        save("now-dropped-landscape")
        val notice = notice()
        for (at in 0..2) assertTrue("Decision$at", tagged("Decision$at").box().left >= notice.right)
        val title = title()
        assertTrue("$notice over $title", title.top >= notice.bottom || title.left >= notice.right)
    }
}
