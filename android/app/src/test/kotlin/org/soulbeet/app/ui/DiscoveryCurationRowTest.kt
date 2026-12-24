package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import java.io.File
import java.time.Duration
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
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.DecisionsOff
import org.soulbeet.app.LocalDecisionsOff
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.DecisionSize
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.media.LocalizedContext

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DiscoveryCurationRowTest {
    @get:Rule val compose = createComposeRule()

    private val pick = DecisionSong("song-a", "Paper Lanterns", "Static Harbor", "pick-a", isDiscovery = true)
    private val next = DecisionSong("song-b", "Moth Lantern", "Hollow Pines", "pick-b", isDiscovery = true)
    private val asked = mutableListOf<String>()
    private var saves = false
    private lateinit var decisions: SongDecisions
    private var song by mutableStateOf(pick)
    private var locale by mutableStateOf("en")
    private var scale by mutableFloatStateOf(1f)
    private var width by mutableStateOf(350.dp)
    private var off by mutableStateOf(DecisionsOff())

    private fun show(size: DecisionSize, keepsRoom: Boolean = false, onNext: (() -> Unit)? = null) {
        decisions = SongDecisions { about, decision ->
            if (!saves || decisions.begin(about, decision)) asked += "$decision ${about.trackId}"
        }
        compose.setContent {
            val context = LocalizedContext.wrap(LocalContext.current, locale)
            CompositionLocalProvider(
                LocalContext provides context,
                LocalConfiguration provides context.resources.configuration,
                LocalDensity provides Density(LocalDensity.current.density, scale),
                LocalSongDecisions provides decisions,
                LocalDecisionsOff provides off,
            ) {
                SoulbeetTheme {
                    Box(Modifier.padding(20.dp).then(if (size == DecisionSize.WORDS) Modifier.width(width) else Modifier)) {
                        Row(Modifier.testTag("Control")) { DiscoveryCurationRow(song, size, keepsRoom = keepsRoom, onNext = onNext) }
                    }
                }
            }
        }
    }

    private fun place(at: Int) = compose.onNodeWithTag("Decision$at", useUnmergedTree = true)
    private fun bounds(vararg at: Int): List<DpRect> = at.map { place(it).getUnclippedBoundsInRoot() }
    private fun says(vararg words: String) = words.forEachIndexed { at, word -> place(at).assertContentDescriptionEquals(word) }
    private fun passes(ms: Long) {
        ShadowSystemClock.advanceBy(Duration.ofMillis(ms))
        compose.mainClock.advanceTimeBy(ms)
        compose.waitForIdle()
    }
    private fun press(at: Int) = place(at).performTouchInput { click(center) }

    @Test
    fun theThreePlacesNeverMoveAndSayWhatTheyDo() {
        show(DecisionSize.WORDS)
        saves = true
        says("Drop", "Favorite &\u00a0keep", "Keep")
        val before = bounds(0, 1, 2)
        for ((left, right) in before.zipWithNext()) assertEquals(8f, (right.left - left.right).value, 0.6f)
        assertEquals("both edges", 350f, (before[2].right - before[0].left).value, 0.6f)
        assertTrue(before.all { it.height >= 48.dp })

        press(1)
        passes(400)
        says("Drop", "Favorite &\u00a0keep", "Keep")
        for (at in 0..2) place(at).assertIsNotEnabled()
        press(0)
        press(2)
        assertEquals(before, bounds(0, 1, 2))

        compose.runOnIdle {
            decisions.end(song)
            song = pick.copy(isDiscovery = false, isStarred = true)
        }
        says("Remove", "Favorited", "Kept")
        place(2).assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion))
        assertEquals(before, bounds(0, 1, 2))
        passes(1_900)
        press(2)
        passes(200)
        says("Remove", "Favorited", "Radio")
        assertEquals(before, bounds(0, 1, 2))
        press(2)
        compose.runOnIdle { assertEquals("a double tap on Kept", listOf("FAVORITE_AND_KEEP song-a"), asked) }
        passes(600)
        press(2)
        compose.runOnIdle { assertEquals("RADIO song-a", asked.last()) }
    }

    /** It leaves with its season, so nobody has to decide about it. */
    @Test
    fun aSeasonalSongIsAddedOrRemovedInThePlacesOfFavoriteAndRemove() {
        val seasonal = pick.copy(isDiscovery = false, isSeasonal = true)
        song = pick.copy(isDiscovery = false)
        show(DecisionSize.WORDS)
        says("Remove", "Favorite", "Radio")
        val before = bounds(0, 1, 2)
        compose.runOnIdle { song = seasonal }
        says("Remove from mix", "Add to library", "Radio")
        assertEquals("nothing moves", before, bounds(0, 1, 2))
        press(0)
        passes(600)

        saves = true
        press(1)
        // The screens show it as a song of the library at once.
        compose.runOnIdle { song = pick.copy(isDiscovery = false) }
        passes(400)
        says("Remove from mix", "Add to library", "Radio")
        for (at in 0..2) place(at).assertIsNotEnabled()
        compose.runOnIdle { decisions.end(song) }
        says("Remove", "Favorite", "Radio")
        assertEquals(before, bounds(0, 1, 2))
        compose.runOnIdle { assertEquals(listOf("REMOVE song-a", "ADD_TO_LIBRARY song-a"), asked) }
    }

    @Test
    fun aSeasonalSongHasOnlyItsHeartInTheRowsAndThePlayerBar() {
        song = pick.copy(isDiscovery = false, isSeasonal = true)
        show(DecisionSize.CIRCLES)
        place(0).assertDoesNotExist()
        place(2).assertContentDescriptionEquals("Favorite")
        compose.runOnIdle {
            decisions.begin(song, SongDecision.ADD_TO_LIBRARY)
            song = pick.copy(isDiscovery = false)
        }
        passes(400)
        place(0).assertDoesNotExist()
        place(2).assertContentDescriptionEquals("Favorite")
    }

    /** Rows and the card on Discover only name their song. */
    @Test
    fun aSongOfADeviceThatIsAwayIsOffInEveryListAndAnswersAPress() {
        show(DecisionSize.CIRCLES)
        press(0)
        for ((songs, answers) in listOf(DecisionsOff(away = setOf("song-a")) to 1, DecisionsOff(leaving = setOf("pick-a")) to 0)) {
            compose.runOnIdle { asked.clear(); off = songs }
            place(0).assertIsNotEnabled()
            place(2).assertIsNotEnabled()
            press(0)
            compose.runOnIdle { assertEquals("$songs", answers, asked.size) }
        }
        compose.runOnIdle { song = next }
        place(0).assertIsEnabled()
        press(0)
        compose.runOnIdle { assertEquals(listOf("DROP song-b"), asked) }
    }

    @Test
    fun aRefusalGivesBackTheThreeChoices() {
        show(DecisionSize.WORDS)
        saves = true
        press(2)
        compose.runOnIdle {
            decisions.end(song)
            song = pick.copy(isDiscovery = false)
        }
        passes(3_000)
        says("Remove", "Favorite", "Radio")
        compose.runOnIdle {
            decisions.cameBack()
            song = pick
        }
        says("Drop", "Favorite &\u00a0keep", "Keep")
        press(2)
        compose.runOnIdle { assertEquals("the choices came back under the finger", 1, asked.size) }
        passes(700)
        press(2)
        compose.runOnIdle { assertEquals(2, asked.size) }
    }

    @Test
    fun aPressNeverDecidesAboutTheSongThatCameUnderTheFinger() {
        show(DecisionSize.CIRCLES)
        val drop = place(0).fetchSemanticsNode().boundsInRoot.center
        compose.onRoot().performTouchInput { down(drop) }
        compose.runOnIdle { song = next }
        compose.waitForIdle()
        compose.onRoot().performTouchInput { up() }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }

        saves = true
        press(0)
        compose.runOnIdle { song = pick }
        press(0)
        press(2)
        compose.runOnIdle { assertEquals("a double tap on Drop", listOf("DROP song-b"), asked) }
        passes(700)
        press(2)
        compose.runOnIdle { assertEquals(listOf("DROP song-b", "KEEP song-a"), asked) }
    }

    @Test
    fun theButtonsOfTheOtherKindOfSongTakeNoPressForAMoment() {
        song = next.copy(isDiscovery = false)
        show(DecisionSize.WORDS)
        press(1)
        compose.runOnIdle { song = pick }
        press(0)
        press(1)
        compose.runOnIdle { assertEquals("the heart became Favorite & keep", listOf("FAVORITE song-b"), asked) }
        passes(600)
        press(0)
        compose.runOnIdle { song = next }
        press(0)
        compose.runOnIdle { assertEquals("the same kind", listOf("FAVORITE song-b", "DROP song-a", "DROP song-b"), asked) }
    }

    @Test
    fun aTouchThatSlidOffDoesNotSwallowTheNextPressWithoutTouch() {
        show(DecisionSize.WORDS)
        val keep = place(2).fetchSemanticsNode().boundsInRoot.center
        compose.onRoot().performTouchInput {
            down(keep)
            moveBy(Offset(0f, 400f))
            up()
        }
        compose.runOnIdle { song = next }
        place(2).performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertEquals(listOf("KEEP song-b"), asked) }
    }

    @Test
    fun theHeartTakesThePlaceOfKeepAfterTheTickAndTheRoomStays() {
        show(DecisionSize.CIRCLES, keepsRoom = true)
        saves = true
        val before = bounds(0, 2)
        val control = compose.onNodeWithTag("Control").getUnclippedBoundsInRoot()
        assertEquals("circles of 40 stand 8 apart in targets of 48", 48f, (before[1].left - before[0].left).value, 0.1f)
        press(2)
        compose.runOnIdle {
            decisions.end(song)
            song = pick.copy(isDiscovery = false)
        }
        place(2).assertContentDescriptionEquals("Kept")
        place(0).assertDoesNotExist()
        passes(2_100)
        place(2).assertContentDescriptionEquals("Favorite")
        assertEquals(before[1], bounds(2).single())
        assertEquals(control, compose.onNodeWithTag("Control").getUnclippedBoundsInRoot())

        compose.runOnIdle { song = next.copy(isDiscovery = false, isStarred = true) }
        place(2).assertContentDescriptionEquals("Favorited")
        assertEquals("an own song keeps the room too", control, compose.onNodeWithTag("Control").getUnclippedBoundsInRoot())
    }

    @Test
    fun nextStandsInThePlaceOfDropWhichWaitsLongerThere() {
        show(DecisionSize.CIRCLES, onNext = { asked += "NEXT ${song.trackId}" })
        val before = bounds(0, 2)
        compose.runOnIdle { song = pick.copy(isDiscovery = false) }
        place(0).assertContentDescriptionEquals("Next track")
        assertEquals("nothing moves", before, bounds(0, 2))
        compose.runOnIdle { song = next.copy(isDiscovery = false) }
        passes(600)
        press(0)
        compose.runOnIdle { song = pick.copy(isDiscovery = false) }
        press(0)
        compose.runOnIdle { song = next }
        place(0).assertContentDescriptionEquals("Drop")
        passes(700)
        press(0)
        press(2)
        passes(900)
        press(0)
        compose.runOnIdle { assertEquals(listOf("NEXT song-b", "NEXT song-a", "KEEP song-b", "DROP song-b"), asked) }
    }

    @Test
    fun rowsHaveDropAndKeepWithTheHeartOfAnOwnSongUnderKeep() {
        decisions = SongDecisions { about, decision -> asked += "$decision ${about.trackId}" }
        compose.setContent {
            CompositionLocalProvider(LocalSongDecisions provides decisions) {
                SoulbeetTheme {
                    Surface(color = LocalSoulbeetColors.current.canvas) {
                        Column(Modifier.testTag("Rows").padding(horizontal = 16.dp, vertical = 8.dp)) {
                            for (row in listOf(pick, next, DecisionSong("song-c", "Quiet Antenna", "Vela Norte"))) {
                                TrackRow(
                                    title = row.title,
                                    artist = row.artist,
                                    durationSecs = 214L,
                                    coverArtId = null,
                                    artAuthority = "test.art",
                                    onClick = {},
                                    song = row,
                                    onAddToQueueClick = {},
                                )
                            }
                        }
                    }
                }
            }
        }
        val drop = compose.onAllNodesWithContentDescription("Drop").apply { assertCountEquals(2) }[0].getUnclippedBoundsInRoot()
        val keep = compose.onAllNodesWithContentDescription("Keep").apply { assertCountEquals(2) }[0].getUnclippedBoundsInRoot()
        val heart = compose.onNodeWithContentDescription("Favorite").getUnclippedBoundsInRoot()
        assertEquals("circles of 40 stand 8 apart in targets of 48", 48f, (keep.left - drop.left).value, 0.1f)
        assertEquals("the heart stands under Keep", keep.left, heart.left)
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { dir ->
            val rows = compose.onNodeWithTag("Rows").fetchSemanticsNode().boundsInRoot
            val picture = Bitmap.createBitmap(rows.width.toInt(), rows.height.toInt(), Bitmap.Config.ARGB_8888)
            val view = WindowInspector.getGlobalWindowViews().last()
            compose.runOnUiThread { view.draw(Canvas(picture).apply { translate(-rows.left, -rows.top) }) }
            File(dir, "rows.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
        compose.onAllNodesWithContentDescription("Keep")[1].performClick()
        compose.runOnIdle { assertEquals(listOf("KEEP song-b"), asked) }
    }

    @Test
    fun noWordIsCutInAnyLanguageAtAnySize() {
        show(DecisionSize.WORDS)
        val forms = mutableMapOf<String, String>()
        for (language in listOf("en", "de", "fr", "es", "ru")) {
            for (size in listOf(1f, 1.15f, 1.3f, 2f)) {
                for (room in listOf<Dp>(280.dp, 298.dp, 320.dp, 350.dp)) {
                    compose.runOnIdle { locale = language; scale = size; width = room }
                    val case = "$language $size $room"
                    val own = pick.copy(isDiscovery = false)
                    val heights = listOf(pick, own, own.copy(isStarred = true), own.copy(isSeasonal = true)).map { shown ->
                        compose.runOnIdle { song = shown }
                        compose.waitForIdle()
                        for (text in words()) {
                            assertFalse("$case ${text.layoutInput.text}", text.isCut())
                        }
                        (0..2).sumOf { bounds(it).single().height.value.toDouble() }
                    }
                    assertEquals("$case keeps its form", 1, heights.distinct().size)
                    val lefts = bounds(0, 1, 2)
                    assertTrue(case, lefts.zipWithNext().all { (a, b) -> b.left >= a.right - 0.5.dp })
                    forms["$language $size $room"] = if (words().isEmpty()) "icons" else if ((lefts[1].width - lefts[0].width).value < 1f) "below" else "beside"
                }
            }
        }
        assertEquals("beside", forms["en 1.0 ${350.dp}"])
        assertEquals("below", forms["de 1.0 ${350.dp}"])
        assertEquals("below", forms["ru 1.0 ${280.dp}"])
        assertEquals("icons", forms["ru 2.0 ${280.dp}"])
    }

    private fun TextLayoutResult.isCut(): Boolean = (0 until lineCount).any { line ->
        isLineEllipsized(line) || getLineRight(line) - getLineLeft(line) > size.width + 1f
    } || getLineEnd(lineCount - 1) < layoutInput.text.length || multiParagraph.height > size.height + 1f

    private fun words(): List<TextLayoutResult> =
        (0..2).flatMap { at ->
            compose.onAllNodes(
                SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult).and(hasAnyAncestor(hasTestTag("Decision$at"))),
                useUnmergedTree = true,
            ).fetchSemanticsNodes().flatMap { node ->
                mutableListOf<TextLayoutResult>().also { node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(it) }
            }
        }
}
