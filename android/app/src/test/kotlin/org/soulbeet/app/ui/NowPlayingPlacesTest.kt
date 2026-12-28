package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.os.SystemClock
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LongState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.UiNotice
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.app.data.LyricLine
import org.soulbeet.app.data.LyricWord
import org.soulbeet.app.data.TrackLyricsData
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.PlayerLyrics
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SleepTimerMode
import org.soulbeet.media.SleepTimerState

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
                        queueActions = QueueActions(), onOpenConnect = {},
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
    fun lyricsOnlyAdvanceBetweenTicksWhileThereAreWordsToFill() {
        val position = MutableStateFlow(10_000L)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            SoulbeetTheme {
                PlayerLyrics(state.value, position, onSeekTo = {}, onFetchLyrics = {})
            }
        }
        fun positionChanges(): Int {
            var changes = 0
            val observer = Snapshot.registerApplyObserver { values, _ ->
                if (values.any { it is LongState }) changes++
            }
            try {
                compose.mainClock.advanceTimeBy(160)
            } finally {
                observer.dispose()
            }
            return changes
        }
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals("line timing only", 0, positionChanges())
        change { now ->
            val lyrics = now.lyricsData!!
            now.copy(lyricsData = lyrics.copy(lines = lyrics.lines.mapIndexed { i, line ->
                if (i == 1) line.copy(words = listOf(LyricWord(9_000L, 10_400L, line.text))) else line
            }))
        }
        compose.mainClock.advanceTimeBy(64)
        assertTrue("filling the line", positionChanges() > 0)
        compose.mainClock.advanceTimeBy(400)
        assertEquals("finished the line", 0, positionChanges())
    }

    /** At 10 seconds the words before "of" are sung. Without word times the whole line is lit. */
    @Test
    fun theSungLineFillsWithColour() {
        val words = listOf("Line " to 9_000L, "2 " to 9_300L, "of " to 11_000L, "the " to 11_400L, "song" to 11_800L)
        show()
        change { now ->
            val lyrics = now.lyricsData!!
            now.copy(
                playback = now.playback.copy(isPlaying = false),
                lyricsData = lyrics.copy(lines = lyrics.lines.mapIndexed { at, line ->
                    if (at == 1) line.copy(words = words.map { (text, start) -> LyricWord(start, null, text) }) else line
                }),
            )
        }
        lyrics(true)
        save("now-lyrics-words")
        val byWord = sungColumns()
        assertTrue("the first letters are sung", byWord.first)
        assertFalse("the last letters are not", byWord.second)
        change { now ->
            val lyrics = now.lyricsData!!
            now.copy(lyricsData = lyrics.copy(lines = lyrics.lines.map { it.copy(words = emptyList()) }))
        }
        save("now-lyrics-line")
        val whole = sungColumns()
        assertTrue("without word times the whole line is lit", whole.first && whole.second)
    }

    /** Whether the first and the last fifth of the sung line have its colour. */
    private fun sungColumns(): Pair<Boolean, Boolean> {
        val node = compose.onNodeWithText("Line 2 of the song", useUnmergedTree = true)
        val layouts = mutableListOf<TextLayoutResult>()
        node.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        val at = node.fetchSemanticsNode().boundsInWindow
        val view = WindowInspector.getGlobalWindowViews().last()
        val picture = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(Canvas(picture)) }
        val length = layouts.single().getLineRight(0)
        fun green(from: Float, to: Float) = (from.toInt() until to.toInt()).any { x ->
            (at.top.toInt() until at.bottom.toInt()).any { y ->
                val pixel = picture.getPixel(at.left.toInt() + x, y)
                Color.green(pixel) > Color.red(pixel) + 60 && Color.green(pixel) > 150
            }
        }
        return green(0f, length / 5) to green(length * 4 / 5, length)
    }

    @Test
    fun lyricsTakeTheBoxOfTheCoverOnAPhone() = lyricsTakeTheBoxOfTheCover("phone")

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h568dp-xhdpi")
    fun lyricsTakeTheBoxOfTheCoverOnASmallPhone() = lyricsTakeTheBoxOfTheCover("small")

    @Test
    @Config(sdk = [34], qualifiers = "en-w800dp-h360dp-land-xhdpi")
    fun lyricsTakeTheBoxOfTheCoverOnItsSide() = lyricsTakeTheBoxOfTheCover("landscape")

    /** Beside the title as well, on an open foldable and on a square phone. */
    @Test
    @Config(sdk = [34], qualifiers = "en-w673dp-h841dp-xhdpi")
    fun lyricsTakeTheBoxOfTheCoverOnAnOpenFoldable() = lyricsTakeTheBoxOfTheCover("foldable")

    @Test
    @Config(sdk = [34], qualifiers = "en-w594dp-h570dp-xhdpi")
    fun lyricsTakeTheBoxOfTheCoverOnASquarePhone() = lyricsTakeTheBoxOfTheCover("titan")

    /** The cover beside the title is too small for lines, so they lie under both and what follows moves down. */
    private fun lyricsLieUnderTheSong(name: String) {
        show()
        fun above() = listOf(tagged("NowPlayingCover").box(), title(), choice(), pause())
        fun follows() = listOf("SeekRail", "Decision0", "Decision1", "Decision2").map { tagged(it) } +
            compose.onNodeWithContentDescription("Rate 3 stars")
        val before = above()
        lyrics(true)
        lyrics(false)
        assertEquals("closed again", before, above())
        lyrics(true)
        save("now-lyrics-$name")
        assertEquals("cover, title, days left and Play stay", before, above())
        val words = tagged("NowPlayingLyrics").box()
        assertEquals(20f, words.left.value, 0.6f)
        assertTrue("under the song: $words", words.top >= title().bottom && words.top >= choice().bottom)
        assertTrue("room for a line of two rows: $words", words.height >= 96.dp && words.bottom <= pause().top)
        compose.onNodeWithText("Line 2 of the song", useUnmergedTree = true).assertIsDisplayed()
        val order = follows().map { it.box() }
        assertTrue("in the same order: $order", words.bottom <= order[0].top && order[0].bottom <= order[1].bottom && order[3].bottom <= order[4].bottom)
        for (part in follows()) {
            part.performScrollTo()
            assertEquals("it can be reached", part.box(), part.assertIsDisplayed().getBoundsInRoot())
            assertTrue("above Play", part.box().bottom <= pause().top)
        }
        save("now-lyrics-$name-end")
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w400dp-h400dp-xhdpi")
    fun lyricsLieUnderTheSongOnALowSquarePhone() = lyricsLieUnderTheSong("square")

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h488dp-xhdpi")
    fun lyricsLieUnderTheSongOnALowPhone() = lyricsLieUnderTheSong("low")

    /** How bright the letters are in the rows of the line that is sung. */
    private fun rowsOfTheSungLine(text: String): List<Int> {
        val line = tagged("NowPlayingLyrics").box().let { words ->
            compose.onNodeWithText(text, useUnmergedTree = true).box().also {
                assertTrue("the whole line stands inside: $it in $words", it.top >= words.top && it.bottom <= words.bottom)
            }
        }
        val laid = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(text, useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(laid) }
        val picture = compose.drawScreen()
        val layout = laid.single()
        val top = px(line.top) + (px(line.height) - layout.size.height) / 2
        return (0 until layout.lineCount).map { row ->
            val from = top + layout.getLineTop(row).toInt()
            val to = top + layout.getLineBottom(row).toInt()
            (from until to).maxOf { y -> (0 until picture.width).maxOf { x -> Color.green(picture.getPixel(x, y)) } }
        }
    }

    private fun px(length: Dp) = with(compose.density) { length.roundToPx() }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h488dp-xhdpi")
    fun everyRowOfTheLineThatIsSungCanBeRead() {
        show()
        val rows = listOf(
            "We wrote it down in light across the water",
            "We wrote it down in light across the water and it carried us all the way to the harbor",
        )
        for ((at, text) in rows.withIndex()) {
            change {
                val lines = List(24) { n -> LyricLine(n * 9_000L, if (n == 1) text else "Line ${n + 1} of the song") }
                it.copy(showLyricsPanel = true, lyricsData = TrackLyricsData(synced = true, lines = lines))
            }
            val bright = rowsOfTheSungLine(text)
            save("now-lyrics-rows-${bright.size}")
            assertEquals("$text: $bright", at + 2, bright.size)
            for (row in bright) assertEquals("no row is pale: $bright", bright.max().toFloat(), row.toFloat(), 12f)
        }
    }

    /** The lower edge fades as long as there is more to see, on a square phone too. */
    @Test
    @Config(sdk = [34], qualifiers = "en-w400dp-h400dp-xhdpi")
    fun theEdgeFadesWhereTheStarsAreFurtherDown() {
        show()
        fun border(): Int {
            val pill = tagged("Decision2").box()
            val picture = compose.drawScreen()
            val x = px((pill.left + pill.right) / 2)
            // The border of the pill, 6 dp inside the target.
            val y = px(pill.bottom - 6.dp)
            return (y - 3..y + 1).maxOf { Color.green(picture.getPixel(x, it)) }
        }
        val stars = compose.onNodeWithContentDescription("Rate 3 stars")
        assertTrue("the stars are further down", stars.box().bottom > pause().top)
        val faded = border()
        save("now-square-more")
        stars.performScrollTo()
        assertTrue("faded $faded, whole ${border()}", faded < border() - 20)
    }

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
    fun theSeekLineRunsFromMarginToMargin() = theSeekLineRunsFromMarginToMargin(390.dp, reachesOut = 6.dp)

    /** A pill is 36 high in a target of 48, a button with its word below the icon fills it. */
    private fun theSeekLineRunsFromMarginToMargin(width: Dp, reachesOut: Dp) {
        assertOnTheMargins("phone", width)
        val rail = tagged("SeekRail").box()
        val time = compose.onNodeWithText("00:10").box()
        assertEquals("the times stand 24 under the line", 24f, (time.middle - rail.middle).value, 1f)
        val buttons = tagged("Decision0").box()
        val stars = compose.onNodeWithContentDescription("Rate 3 stars").box()
        val above = stars.middle - (buttons.bottom - reachesOut)
        val under = pause().top - stars.middle
        assertEquals("the stars stand even between the rows: $above and $under", above.value, under.value, 1f)
        change { it.copy(playback = it.playback.copy(isPendingDiscovery = true)) }
        val cover = tagged("NowPlayingCover").box()
        assertEquals("the line under the cover", 12f, (choice().top - cover.bottom).value, 0.6f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h640dp-xhdpi")
    fun theRowsStandEvenOnASmallPhone() = theSeekLineRunsFromMarginToMargin(360.dp, reachesOut = 0.dp)

    @Test
    @Config(sdk = [34], qualifiers = "en-w400dp-h400dp-xhdpi")
    fun theSmallCoverBeginsOnTheMargin() {
        assertOnTheMargins("square", 400.dp)
        val cover = tagged("NowPlayingCover").box()
        assertEquals(20f, cover.left.value, 0.6f)
        assertEquals("the title stands 16 beside it", 16f, (title().left - cover.right).value, 0.6f)
    }

    /** Two buttons stand on its right and one on its left, or a sleep timer that counts. */
    @Test
    fun theNameOfThePlaylistStandsInTheMiddle() {
        show()
        own()
        change { it.copy(playback = it.playback.copy(sourceLabel = "Christmas Mix")) }
        fun assertInTheMiddle(name: String) {
            save("header-$name")
            val source = compose.onNodeWithText("CHRISTMAS MIX", useUnmergedTree = true).box()
            assertEquals(name, 195f, ((source.left + source.right) / 2).value, 0.6f)
        }
        assertInTheMiddle("plain")
        change {
            it.copy(playback = it.playback.copy(sleepTimer = SleepTimerState(SleepTimerMode.DURATION, remainingSeconds = 1_800)))
        }
        assertInTheMiddle("timer")

        // A long name takes the free room between the buttons and covers none of them.
        val long = "Quiet Songs For The Long Way Home In The Snow"
        change { it.copy(playback = it.playback.copy(sourceLabel = long)) }
        save("header-long")
        val name = compose.onNodeWithText(long.uppercase(), useUnmergedTree = true).box()
        val collapse = compose.onNodeWithContentDescription("Collapse", substring = true).box()
        val timer = compose.onNodeWithContentDescription("Sleep Timer active", substring = true).box()
        assertTrue("$name", name.left >= collapse.right && name.right <= timer.left)
    }

    /** Every part stands where it stands for a song of the library. */
    private fun aSeasonalSongMovesNothing(name: String) {
        show()
        own()
        change { it.copy(playback = it.playback.copy(sourceLabel = "Christmas Mix")) }
        fun places() = listOf("NowPlayingCover", "Decision0", "Decision1", "Decision2", "SeekRail").map { tagged(it).box() } + title() + pause()
        val before = places()
        change {
            val song = buildFallbackFfiTrack("song-a", "Paper Lanterns", "Static Harbor", "Glass Atlas", "drive", 252_000uL)
            it.copy(currentTrackDetails = song.copy(isDiscovery = true, isSeasonal = true))
        }
        save("now-seasonal-$name")
        for (word in listOf(R.string.player_remove_from_mix, R.string.player_add_to_library, R.string.player_radio)) {
            compose.onNodeWithContentDescription(RuntimeEnvironment.getApplication().getString(word)).assertExists()
        }
        assertEquals(before, places())
        change {
            it.copy(playback = it.playback.copy(sleepTimer = SleepTimerState(SleepTimerMode.DURATION, remainingSeconds = 1_800)))
        }
        save("now-seasonal-$name-timer")
    }

    @Test
    fun aSeasonalSongMovesNothingOnAPhone() = aSeasonalSongMovesNothing("phone")

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h568dp-xhdpi")
    fun aSeasonalSongMovesNothingOnASmallPhone() = aSeasonalSongMovesNothing("small")

    @Test
    @Config(sdk = [34], qualifiers = "fr-w360dp-h740dp-xhdpi")
    fun aSeasonalSongMovesNothingInFrench() = aSeasonalSongMovesNothing("fr")

    @Test
    @Config(sdk = [34], qualifiers = "en-w800dp-h360dp-land-xhdpi")
    fun aSeasonalSongMovesNothingOnItsSide() = aSeasonalSongMovesNothing("landscape")

    @Test
    @Config(sdk = [34], qualifiers = "en-w673dp-h841dp-xhdpi")
    fun aSeasonalSongMovesNothingOnAnOpenFoldable() = aSeasonalSongMovesNothing("foldable")

    @Test
    @Config(sdk = [34], qualifiers = "en-w400dp-h400dp-xhdpi")
    fun aSeasonalSongMovesNothingOnASquarePhone() = aSeasonalSongMovesNothing("square")

    private fun drop() = change {
        val end = SystemClock.elapsedRealtime() + 4_000
        it.copy(undoNotice = UndoNotice("drop:pick-z", UndoMessage.Text(R.string.undo_dropped, "Moth Lantern"), end))
    }

    private fun notice(): DpRect {
        val undo = compose.onNodeWithText("Undo").assertIsDisplayed().box()
        val words = compose.onNodeWithText("Moth Lantern", substring = true, useUnmergedTree = true).box()
        return DpRect(words.left - 16.dp, minOf(undo.top, words.top), undo.right, maxOf(undo.bottom, words.bottom))
    }

    /** The same song on another device, with the line that says so. */
    private fun control() = change {
        val music = buildPlaybackSnapshotFromState(it.playback, 10_000L, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF)
        val device = FfiConnectDevice("desk", "Studio PC", FfiDevicePlatform.DESKTOP, true, 100L, music)
        it.copy(connectState = FfiConnectState(true, listOf(device), "desk", mapOf("desk" to music)), controlledDeviceId = "desk")
    }

    private fun undoStandsBelowTheLineAboutTheDevice(name: String, words: Boolean = true) {
        show()
        fun places() = listOf("Decision0", "Decision1", "Decision2").map { tagged(it).box() } + pause()
        val here = pause()
        control()
        val pressed = places()
        save("now-elsewhere-$name")
        drop()
        compose.focusSheet()
        save("now-elsewhere-undo-$name")
        val line = tagged("MusicStrip").assertIsDisplayed().box()
        val undo = notice()
        assertTrue("$undo below $line", undo.top >= line.bottom)
        if (words) {
            compose.onNodeWithText("Playing on Studio PC").assertIsDisplayed()
        } else {
            compose.onNodeWithContentDescription("Playing on Studio PC").assertIsDisplayed()
            assertEquals("a sign", 48.dp to 48.dp, line.right - line.left to line.bottom - line.top)
            assertEquals("Play stands where it stands for music here", here, pressed.last())
        }
        for (choice in pressed.dropLast(1)) assertTrue("$choice is in sight", choice.bottom <= pressed.last().top)
        for (button in pressed) {
            val apart = undo.bottom <= button.top || button.bottom <= undo.top || undo.right <= button.left || button.right <= undo.left
            assertTrue("$undo covers $button", apart)
        }
        assertEquals("nothing moves", pressed, places())
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h568dp-xhdpi")
    fun undoStandsBelowTheLineAboutTheDeviceOnASmallPhone() = undoStandsBelowTheLineAboutTheDevice("small")

    @Test
    @Config(sdk = [34], qualifiers = "en-w640dp-h320dp-land-xhdpi")
    fun undoStandsBelowTheLineAboutTheDeviceOnItsSide() = undoStandsBelowTheLineAboutTheDevice("side")

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h440dp-xhdpi")
    fun undoStandsBelowTheSignOfTheDeviceInHalfAScreen() = undoStandsBelowTheLineAboutTheDevice("half", words = false)

    /** Drop, and within the five seconds the next song cannot be kept. */
    private fun aRefusalStandsBelowUndo(name: String) {
        show()
        drop()
        compose.focusSheet()
        val app = RuntimeEnvironment.getApplication()
        val undo = compose.onNodeWithText(app.getString(R.string.modal_undo))
        val stands = undo.fetchSemanticsNode().boundsInWindow
        val reason = app.getString(R.string.player_keep_failed, "Paper Lanterns", "Something went wrong on the server")
        change { it.copy(notice = UiNotice(reason, isError = true)) }
        if (System.getenv("SOULBEET_SCREENSHOT_DIR") != null) {
            File(System.getenv("SOULBEET_SCREENSHOT_DIR"), "now-refused-beside-undo-$name.png").outputStream()
                .use { compose.drawScreen().compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
        val dp = app.resources.displayMetrics.density
        fun refusal() = compose.runOnIdle {
            val popup = WindowInspector.getGlobalWindowViews().last()
            val at = popup.layoutParams as WindowManager.LayoutParams
            // The popup has a margin of 10 dp above and below the notice.
            Rect(at.x.toFloat(), at.y + 10 * dp, at.x + popup.width.toFloat(), at.y + popup.height - 10 * dp)
        }
        compose.onNodeWithText(reason).assertIsDisplayed()
        assertEquals("Undo does not move", stands, undo.fetchSemanticsNode().boundsInWindow)
        // Two rows of words are higher than the button, and 8 dp of the notice are around them.
        val words = compose.onNodeWithText("Moth Lantern", substring = true, useUnmergedTree = true).fetchSemanticsNode().boundsInWindow
        val ends = maxOf(stands.bottom, words.bottom + 8 * dp) + 8 * dp
        val says = refusal()
        assertEquals("8 below Undo", ends, says.top, 2f)
        assertEquals("it begins with Undo", words.left - 16 * dp, says.left, 2f)
        assertEquals("and ends with it", stands.right, says.right, 2f)
        for (at in 0..2) {
            val choice = tagged("Decision$at").fetchSemanticsNode().boundsInWindow
            assertFalse("$says over Decision$at $choice", says.overlaps(choice))
        }
        change { it.copy(undoNotice = null) }
        assertEquals("it stays there when Undo has gone", says, refusal())
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w390dp-h844dp-xhdpi")
    fun aRefusalStandsBelowUndoInGerman() = aRefusalStandsBelowUndo("de")

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun aRefusalStandsBelowUndoInRussian() = aRefusalStandsBelowUndo("ru")

    @Test
    @Config(sdk = [34], qualifiers = "en-w800dp-h360dp-land-xhdpi")
    fun aRefusalStandsBelowUndoOnItsSide() = aRefusalStandsBelowUndo("landscape")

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
