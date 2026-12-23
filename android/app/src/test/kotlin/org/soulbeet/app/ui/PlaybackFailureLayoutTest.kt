package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import android.view.inspector.WindowInspector
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescriptionExactly
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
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
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.core.FfiConnectState
import org.soulbeet.media.FailureAction
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import java.io.File
import java.time.Duration
import org.soulbeet.media.R as MediaR

/** A song that does not play borrows places in the player. SOULBEET_SCREENSHOT_DIR saves each. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class PlaybackFailureLayoutTest {
    @get:Rule val compose = createComposeRule()

    private val song = MediaPlaybackUiState(
        currentTrackId = "song", title = "Night Drive", artist = "Avery Lane", album = "Glass Atlas",
        coverArtId = "drive", isPlaying = true, playWhenReady = true, durationMs = 180_000L,
        queueTrackIds = listOf("song", "next"),
    )
    private val playback = mutableStateOf(song)
    private val width = mutableStateOf(390.dp)
    private val presses = mutableListOf<String>()
    private lateinit var view: View
    private lateinit var input: InputModeManager

    private fun text(id: Int, vararg args: Any) = RuntimeEnvironment.getApplication().getString(id, *args)
    private val pause get() = text(R.string.android_player_pause_cd)
    private val heart get() = text(R.string.player_favorite_short)
    private val devices get() = text(R.string.android_topbar_connect_cd)
    private val retry get() = text(MediaR.string.player_retry_song, song.title)
    private val load = PlaybackNotice.Failed(PlaybackFailure.LOAD)

    private val notices: Map<PlaybackNotice, String>
        get() = buildMap {
            put(PlaybackNotice.Trying, pause)
            put(PlaybackNotice.Retrying, pause)
            for (cause in PlaybackFailure.entries) {
                val name = when (cause.action) {
                    FailureAction.RETRY -> retry
                    FailureAction.GO_ONLINE -> text(MediaR.string.player_go_online)
                    null -> text(R.string.android_player_play_cd)
                }
                put(PlaybackNotice.Failed(cause), name)
            }
        }

    private fun state() = AppUiState(
        isBooting = false,
        playback = playback.value,
        connectState = FfiConnectState(true, emptyList(), null, emptyMap()),
    )

    private fun show(fontScale: Float = 1f, content: @Composable () -> Unit) {
        RuntimeEnvironment.setFontScale(fontScale)
        cachePlayerTestArtwork()
        compose.setContent {
            view = LocalView.current
            input = LocalInputModeManager.current
            SoulbeetTheme(content = content)
        }
    }

    private fun showBar(fontScale: Float = 1f) = show(fontScale) {
        Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas), contentAlignment = Alignment.BottomCenter) {
            Box(Modifier.width(width.value)) {
                StudioBottomPanel(AppTab.LIBRARY, {}, "test.art", "drive", true) { tint ->
                    MiniPlayer(
                        state(), MutableStateFlow(45_000L), "test.art",
                        onExpand = { presses += "expand" }, onOpenConnect = {},
                        onTogglePlayPause = { presses += "toggle" }, onRecover = { presses += it.name },
                        onSeekTo = {}, onSkipNext = {}, onSkipPrevious = {}, onArtworkTint = tint,
                    )
                }
            }
        }
    }

    private fun showSheet(fontScale: Float = 1f) = show(fontScale) {
        NowPlayingSheet(
            state = state(), playbackPositionMs = MutableStateFlow(45_000L), artAuthority = "test.art",
            onDismiss = {}, onTogglePlayPause = { presses += "toggle" }, onRecover = { presses += it.name },
            onSkipNext = {}, onSkipPrevious = {}, onSeekTo = {}, onToggleShuffle = {}, onCycleRepeat = {},
            onRate = {},
            onAddToPlaylist = {}, onShareTrack = {}, onClickPlayingFrom = {},
            onClickTitleOrAlbum = {}, onClickArtist = { presses += "artist" }, onToggleLyrics = {}, onFetchLyrics = {},
            onOpenQueue = {}, onDismissQueue = {}, queueActions = QueueActions(), onOpenConnect = {},
            onClaimActiveDevice = {}, onSetRemoteVolume = {}, onToggleRemoteMute = {},
        )
    }

    private fun play(notice: PlaybackNotice?) {
        val still = notice is PlaybackNotice.Failed
        // A spinner and the running strip never let the clock rest.
        compose.mainClock.autoAdvance = notice != PlaybackNotice.Retrying && notice != PlaybackNotice.Trying
        compose.runOnIdle {
            playback.value = song.copy(notice = notice, isPlaying = notice == null, playWhenReady = !still)
        }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(700)
        later()
    }

    /** Long enough that the next press is no double click. */
    private fun later() = ShadowSystemClock.advanceBy(Duration.ofMillis(600))

    private fun capture(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        val window = WindowInspector.getGlobalWindowViews().last()
        val left = ((window.width / compose.density.density - width.value.value) / 2 * compose.density.density).toInt()
        val bitmap = Bitmap.createBitmap(window.width - 2 * left, window.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { window.draw(Canvas(bitmap).apply { translate(-left.toFloat(), 0f) }) }
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
    }

    /** The button itself: the message next to it can say the same. */
    private fun button(name: String) = compose.onNode(hasContentDescriptionExactly(name) and hasClickAction())

    private fun byText(words: String) = compose.onNodeWithText(words, useUnmergedTree = true)
    private fun byTag(tag: String) = compose.onNodeWithTag(tag, useUnmergedTree = true)

    private fun message(notice: PlaybackNotice) = byText(text(notice.label))

    /** Now Playing has room to say where a music server is connected. */
    private fun messageInSheet(notice: PlaybackNotice): SemanticsNodeInteraction {
        val sentence = byText(text(notice.detail))
        return if (sentence.isDisplayed()) sentence else message(notice)
    }

    private fun SemanticsNodeInteraction.cut(): Boolean {
        val layouts = mutableListOf<TextLayoutResult>()
        performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        return layouts.single().run { isLineEllipsized(lineCount - 1) }
    }

    private fun measure(line: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        File(dir).apply { mkdirs() }.resolve("measured.txt").appendText("$line\n")
    }

    private fun checkBar(language: String) {
        showBar()
        for (size in listOf(320, 360, 390, 400)) {
            width.value = size.dp
            play(null)
            fun places(control: String) = listOf(
                byTag("MiniPlayerArtwork"), byTag("MiniPlayerTitle"), byTag("MiniPlayerRail"), byTag("StudioBottomPanel"), button(control),
            ).map { it.getUnclippedBoundsInRoot() }
            val before = places(pause)
            val hearts = button(heart).getUnclippedBoundsInRoot()
            val cast = if (size >= 360) button(devices).getUnclippedBoundsInRoot() else null
            val artist = byText(song.artist).getUnclippedBoundsInRoot()
            if (language != "ru") capture("bar-$language-$size-playing")
            for ((notice, control) in notices) {
                play(notice)
                assertEquals("$language $size $notice", before, places(control))
                button(control).assertWidthIsAtLeast(48.dp)
                val tools = notice == PlaybackNotice.Trying
                if (tools && cast != null) {
                    assertEquals("$language $size", cast, button(devices).getUnclippedBoundsInRoot())
                } else {
                    button(devices).assertDoesNotExist()
                }
                capture("bar-$language-$size-${name(notice)}")
                val words = message(notice)
                // Beside its buttons "Trying again" is whole, or the artist stays.
                if (tools && !words.isDisplayed()) {
                    byText(song.artist).assertIsDisplayed()
                    continue
                }
                val at = words.getUnclippedBoundsInRoot()
                assertEquals(artist.left, at.left)
                assertEquals((artist.top + artist.bottom).value / 2, (at.top + at.bottom).value / 2, 0.5f)
                assertFalse("$language $size ${text(notice.label)} is cut", words.cut())
                // The icon in the next button stands 14 dp inside it.
                val room = if (tools) (cast?.left ?: hearts.left) + 14.dp else before.last().left
                assertTrue("$language $size ${text(notice.label)}", at.right + 8.dp <= room)
                measure("bar $language $size $notice message=${at.right - at.left} play=${before.last()} artist=$at")
            }
            play(null)
            assertEquals(before, places(pause))
        }
    }

    private fun name(notice: PlaybackNotice) = when (notice) {
        PlaybackNotice.Trying -> "trying"
        PlaybackNotice.Retrying -> "retrying"
        is PlaybackNotice.Failed -> notice.cause.name.lowercase().replace('_', '-')
    }

    @Test fun theBarStaysStillInEnglish() = checkBar("en")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theBarStaysStillInGerman() = checkBar("de")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun theBarStaysStillInRussian() = checkBar("ru")

    @Test
    fun oneButtonForEachCauseAndNoneWithoutOne() {
        showBar()
        for ((notice, control) in notices) {
            play(notice)
            val shown = button(control)
            if (notice == PlaybackNotice.Failed(PlaybackFailure.MISSING)) shown.assertIsNotEnabled() else shown.performClick()
        }
        // Never the song behind it.
        compose.runOnIdle {
            assertEquals(listOf("toggle", "toggle", "RETRY", "RETRY", "RETRY", "GO_ONLINE", "RETRY"), presses)
        }
    }

    @Test
    fun aDoubleClickOnRetryIsOnePressAndALaterOnePauses() {
        showBar()
        play(load)
        button(retry).performClick()
        compose.mainClock.autoAdvance = false
        compose.runOnIdle { playback.value = song.copy(notice = PlaybackNotice.Retrying, isPlaying = false, isBuffering = true) }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(100)
        ShadowSystemClock.advanceBy(Duration.ofMillis(200))
        button(pause).performClick()
        compose.runOnUiThread { assertEquals(listOf("RETRY"), presses) }
        later()
        button(pause).performClick()
        compose.runOnUiThread { assertEquals(listOf("RETRY", "toggle"), presses) }
    }

    @Test
    fun buttonsGiveTheirPlacesToAReasonAndComeBackToThem() {
        showBar()
        for (size in listOf(360, 390, 411)) {
            width.value = size.dp
            play(null)
            val before = listOf(heart, devices).map { button(it).getUnclippedBoundsInRoot() }
            play(PlaybackNotice.Trying)
            assertEquals("$size", before, listOf(heart, devices).map { button(it).getUnclippedBoundsInRoot() })
            for (notice in listOf(load, PlaybackNotice.Retrying)) {
                play(notice)
                button(heart).assertDoesNotExist()
                button(devices).assertDoesNotExist()
            }
            play(null)
            assertEquals("$size", before, listOf(heart, devices).map { button(it).getUnclippedBoundsInRoot() })
        }
    }

    @Test
    @Config(qualifiers = "en-w480dp-h844dp-xhdpi")
    fun theDevicesStayBesideAMessageWhereItFits() {
        width.value = 480.dp
        showBar()
        play(null)
        val before = button(devices).getUnclippedBoundsInRoot()
        for (notice in listOf(PlaybackNotice.Trying, load, PlaybackNotice.Retrying)) {
            play(notice)
            assertEquals("$notice", before, button(devices).getUnclippedBoundsInRoot())
            assertFalse(message(notice).cut())
        }
    }

    @Test
    @OptIn(ExperimentalComposeUiApi::class)
    fun theSongAndTheReasonAreSpokenOnceAndTheButtonNamesTheSong() {
        showBar()
        play(load)
        val sentence = "Night Drive. ${text(PlaybackFailure.LOAD.detail)}"
        compose.onNodeWithContentDescription(sentence, useUnmergedTree = true)
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
        // The row reads the song and the reason, each once.
        byText(song.title).assertDoesNotExist()
        compose.runOnIdle { input.requestInputMode(InputMode.Keyboard) }
        button("Retry Night Drive").assertHeightIsAtLeast(48.dp)
            .performSemanticsAction(SemanticsActions.RequestFocus).assertIsFocused()
        play(PlaybackNotice.Trying)
        compose.onNodeWithContentDescription(text(MediaR.string.player_trying_again), useUnmergedTree = true)
            .assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.LiveRegion))
        play(null)
        button(pause).assertIsFocused()
        byText(song.artist).assertTextEquals(song.artist)
    }

    private fun checkSheet(language: String, fontScale: Float = 1f) {
        showSheet(fontScale)
        play(null)
        val size = view.resources.configuration.screenWidthDp
        width.value = size.dp
        fun places(control: String): List<DpRect> = listOf(
            byTag("NowPlayingCover"), byText(song.title), byText("00:45"),
            button(text(R.string.android_player_prev_cd)),
            button(text(R.string.android_player_next_cd)),
            button(control),
        ).map { it.getBoundsInRoot() }
        val before = places(pause)
        val artist = byText(song.artist).getBoundsInRoot()
        val suffix = if (fontScale > 1f) "-large" else ""
        capture("sheet-$language-$size$suffix-playing")
        for ((notice, control) in notices) {
            play(notice)
            assertEquals("$language $size $notice", before, places(control))
            val words = messageInSheet(notice)
            val at = words.getBoundsInRoot()
            assertEquals(artist.top, at.top)
            assertFalse("$language ${text(notice.label)} is cut", words.cut())
            measure("sheet $language $size x$fontScale $notice message=${at.right - at.left} artist=$artist at=$at")
            capture("sheet-$language-$size$suffix-${name(notice)}")
        }
        play(null)
        assertEquals(before, places(pause))
    }

    @Test fun nowPlayingStaysStillInEnglish() = checkSheet("en")

    private fun checkWhereAMusicServerIsConnected() {
        showSheet(1.3f)
        play(PlaybackNotice.Failed(PlaybackFailure.NO_SERVER))
        val sentence = byText(text(MediaR.string.player_failed_no_server_tv))
        sentence.assertIsDisplayed()
        assertFalse(sentence.cut())
        button(retry).assertIsEnabled()
    }

    @Test
    @Config(qualifiers = "en-w360dp-h800dp-xhdpi")
    fun nowPlayingSaysWhereAMusicServerIsConnected() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "de-w360dp-h800dp-xhdpi")
    fun nowPlayingSaysWhereAMusicServerIsConnectedInGerman() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "es-w360dp-h800dp-xhdpi")
    fun nowPlayingSaysWhereAMusicServerIsConnectedInSpanish() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "fr-w360dp-h800dp-xhdpi")
    fun nowPlayingSaysWhereAMusicServerIsConnectedInFrench() = checkWhereAMusicServerIsConnected()

    @Test
    @Config(qualifiers = "ru-w360dp-h800dp-xhdpi")
    fun nowPlayingSaysWhereAMusicServerIsConnectedInRussian() = checkWhereAMusicServerIsConnected()

    /** Below 390 dp the longest reasons are too long for very large text. They are always spoken. */
    private fun checkLargeText(language: String, fontScale: Float) {
        showBar(fontScale)
        for (size in listOf(320, 360, 390, 411)) {
            width.value = size.dp
            play(null)
            val casts = button(devices).takeIf { size >= 360 }?.getUnclippedBoundsInRoot()
            fun places(control: String) = listOf(
                byTag("MiniPlayerArtwork"), byTag("MiniPlayerRail"), byTag("StudioBottomPanel"), button(control),
            ).map { it.getUnclippedBoundsInRoot() }
            val before = places(pause)
            // The words of the title get the room of the heart.
            fun title() = byTag("MiniPlayerTitle").getUnclippedBoundsInRoot().run { Triple(left, top, bottom) }
            val titleBefore = title()
            var castShown: Boolean? = null
            for ((notice, control) in notices) {
                play(notice)
                val case = "$language $size x$fontScale ${text(notice.label)}"
                assertEquals(case, before, places(control))
                assertEquals(case, titleBefore, title())
                capture("bar-$language-$size-x$fontScale-${name(notice)}")
                val spoken = if (notice is PlaybackNotice.Failed) "${song.title}. ${text(notice.detail)}" else text(notice.detail)
                compose.onNodeWithContentDescription(spoken, useUnmergedTree = true).assertExists()
                if (notice == PlaybackNotice.Trying) {
                    if (casts != null) assertEquals(case, casts, button(devices).getUnclippedBoundsInRoot())
                    // Whole, or the artist stays.
                    if (message(notice).isDisplayed()) assertFalse(case, message(notice).cut()) else byText(song.artist).assertIsDisplayed()
                    continue
                }
                val cast = button(devices).isDisplayed()
                assertEquals("$case: Cast never comes or goes between two reasons", castShown ?: cast, cast)
                castShown = cast
                val cut = message(notice).cut()
                if (cast) assertFalse("$case is cut beside Cast", cut)
                if (fontScale < 1.5f || size >= 390) assertFalse("$case is cut", cut)
            }
        }
    }

    @Test fun theBarReadsWholeWithLargerText() = checkLargeText("en", 1.3f)

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theBarReadsWholeWithLargerTextInGerman() = checkLargeText("de", 1.3f)

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun theBarReadsWholeWithLargerTextInRussian() = checkLargeText("ru", 1.3f)

    @Test fun theBarStaysStillWithVeryLargeText() = checkLargeText("en", 2f)

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nowPlayingStaysStillInGermanOnASmallPhone() = checkSheet("de")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nowPlayingStaysStillInRussianWithLargeText() = checkSheet("ru", 1.5f)

    @Test
    fun nowPlayingRetriesAndLeavesTheArtistAlone() {
        showSheet()
        play(load)
        button(retry).performClick()
        compose.onNodeWithText(song.artist).assertDoesNotExist()
        play(PlaybackNotice.Failed(PlaybackFailure.MISSING))
        button(text(R.string.android_player_play_cd)).assertIsNotEnabled()
        compose.runOnIdle { assertEquals(listOf("RETRY"), presses) }
    }
}
