package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import java.io.File
import java.time.Instant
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
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.NewPicks
import org.soulbeet.app.ui.screens.ShownPick
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.media.MediaPlaybackUiState

/** The one card for new songs on Discover. SOULBEET_SCREENSHOT_DIR saves it. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class NewPicksTest {
    @get:Rule val compose = createComposeRule()

    private fun pick(id: String, reason: String? = null) = TriageCardItem(
        discovery = FfiDiscoveryTrack(
            id = "pick-$id",
            songId = "song-$id",
            artist = "Static Harbor",
            title = "Song $id",
            album = "Glass Atlas",
            folderPath = null,
            profileSlug = "fresh_picks",
            mixSlug = "weekly_radar",
            status = "pending",
            createdAt = "2026-12-01T12:00:00Z",
            expiresAt = null,
            reasonJson = reason,
            excludeFromCoreTaste = false,
            updatedAt = 1_700_000_000L,
        ),
        track = null,
        isOfflineCached = false,
    )

    @Test
    fun theCardStaysOnItsSongAndGoesOnFromItsPlace() {
        val all = listOf("a", "b", "c")
        val first = ShownPick().follow(all)
        assertEquals("a", first.id)
        val second = first.next(all)
        assertEquals(ShownPick(1, "b"), second)

        assertEquals("a pick before it left", ShownPick(0, "b"), second.follow(listOf("b", "c")))
        assertEquals("new picks came first", ShownPick(2, "b"), second.follow(listOf("x", "a", "b", "c")))
        val decided = second.follow(listOf("a", "c"))
        assertEquals("the next one stands in its place", ShownPick(1, "c", left = "b"), decided)
        assertEquals("Undo or a refusal", ShownPick(1, "b"), decided.follow(all))
        assertEquals("the last one was decided", ShownPick(0, "a", left = "c"), ShownPick(1, "c").follow(listOf("a")))
        assertEquals("round again", ShownPick(0, "a"), ShownPick(2, "c").next(all))
    }

    @Test
    fun theButtonsDecideAboutTheSongOnTheCardAndStayWhereTheyAre() {
        val asked = mutableListOf<String>()
        val long = """{"summary":"Because you often play Avery Lane and the Night Owls late in the evening"}"""
        val state = mutableStateOf(
            AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, triageDeck = listOf(pick("a"), pick("b", long), pick("c"))),
        )
        val decisions = SongDecisions { song, decision -> asked += "$decision ${song.title}" }
        compose.setContent {
            SoulbeetTheme {
                CompositionLocalProvider(LocalSongDecisions provides decisions) {
                    Box(Modifier.padding(horizontal = 16.dp)) {
                        NewPicks(state.value, mixes = emptyList(), artAuthority = "test.art", onPreview = { asked += "play ${it.discovery.title}" })
                    }
                }
            }
        }
        fun places() = listOf("Drop", "Favorite &\u00a0keep", "Keep", "Skip").map {
            (if (it == "Skip") compose.onNodeWithText(it) else compose.onNodeWithContentDescription(it)).getUnclippedBoundsInRoot()
        }
        compose.onNodeWithText("Song a").assertIsDisplayed()
        compose.onNodeWithText("1\u00a0of\u00a03").assertIsDisplayed()
        val before = places()
        compose.onNodeWithText("Skip").performClick()
        compose.onNodeWithText("Song b").assertIsDisplayed()
        assertEquals("a long reason moves nothing", before, places())

        compose.onNodeWithTag("Decision2").performClick()
        compose.runOnIdle {
            assertEquals(listOf("KEEP Song b"), asked)
            state.value = state.value.copy(triageDeck = listOf(pick("a"), pick("c")))
        }
        compose.onNodeWithText("Song c").assertIsDisplayed()
        assertEquals(before, places())

        compose.runOnIdle { state.value = state.value.copy(triageDeck = listOf(pick("a"))) }
        compose.onNodeWithText("Skip").assertIsNotEnabled()
        compose.runOnIdle { state.value = state.value.copy(triageDeck = emptyList()) }
        compose.onNodeWithText("Skip").assertDoesNotExist()
        compose.runOnIdle { assertEquals("nothing else was asked for", 1, asked.size) }
        assertEquals(SongDecision.KEEP.name, asked.single().substringBefore(' '))
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w390dp-h844dp-xhdpi")
    fun aCardWithoutAReasonKeepsNoRoomForOneAndGoesOnInTheWordsOfTheWebsite() {
        val state = mutableStateOf(AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, triageDeck = listOf(pick("a"), pick("b"))))
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.padding(horizontal = 16.dp)) {
                    NewPicks(state.value, mixes = emptyList(), artAuthority = "test.art", onPreview = {})
                }
            }
        }
        fun gap(): Float {
            val cover = compose.onNodeWithText("Song a").getUnclippedBoundsInRoot().bottom
            return (compose.onNodeWithTag("Decision0").getUnclippedBoundsInRoot().top - cover).value
        }
        compose.onNodeWithText("Weiter").assertIsDisplayed()
        val without = gap()
        assertTrue("artist, 16 and the edge of the target: $without", without <= 40f)
        compose.runOnIdle {
            val long = """{"summary":"Weil du oft Avery Lane hörst"}"""
            state.value = state.value.copy(triageDeck = listOf(pick("a"), pick("b", long)))
        }
        compose.waitForIdle()
        assertTrue("the same room for every song of a list with reasons", gap() > without + 30f)
    }

    @Test
    fun theButtonOfThePickThatPlaysSaysWhatAPressDoes() {
        val plays = MediaPlaybackUiState(currentTrackId = "song-a", isPlaying = true, queueWaits = true)
        val state = mutableStateOf(
            AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, triageDeck = listOf(pick("a"), pick("b")), playback = plays),
        )
        compose.setContent {
            SoulbeetTheme { NewPicks(state.value, mixes = emptyList(), artAuthority = "test.art", onPreview = {}) }
        }
        compose.onNodeWithContentDescription("Pause preview").assertIsDisplayed()
        compose.runOnIdle { state.value = state.value.copy(playback = plays.copy(hasOnlyPicks = true)) }
        compose.onNodeWithContentDescription("Stop preview").assertIsDisplayed()
        compose.onNodeWithText("Skip").performClick()
        compose.onNodeWithContentDescription("Play preview").assertIsDisplayed()
    }

    private fun card(name: String, width: Int, below: Boolean) {
        cachePlayerTestArtwork()
        val shown = pick("a").let { item ->
            val leaves = Instant.now().plusSeconds(9 * 86_400 + 3_600).toString()
            item.copy(discovery = item.discovery.copy(title = "Paper Lanterns", expiresAt = leaves))
        }
        val state = AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, triageDeck = listOf(shown, pick("b"), pick("c")))
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas).padding(16.dp)) {
                    NewPicks(state, mixes = emptyList(), artAuthority = "test.art", onPreview = {})
                }
            }
        }
        compose.waitForIdle()
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { dir ->
            val view = WindowInspector.getGlobalWindowViews().last()
            val picture = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            compose.runOnUiThread { view.draw(Canvas(picture)) }
            File(dir).mkdirs()
            File(dir, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
        val places = (0..2).map { compose.onNodeWithTag("Decision$it", useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot() }
        for ((left, right) in places.zipWithNext()) assertEquals(name, 8f, (right.left - left.right).value, 0.6f)
        assertEquals("$name: the inside of the card", 31f, places.first().left.value, 1.1f)
        assertEquals("$name: the inside of the card", 31f, (width.dp - places.last().right).value, 1.1f)
        assertEquals("$name: words below", below, places[1].right - places[1].left - (places[0].right - places[0].left) < 1.dp)
        assertTrue(name, places.all { it.bottom <= 300.dp })
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h300dp-xhdpi")
    fun wordsStandBesideTheirIconsOnAPhone() = card("card-390", 390, below = false)

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h300dp-xhdpi")
    fun wordsStandBelowOnANarrowPhone() = card("card-320", 320, below = true)

    @Test
    @Config(sdk = [34], qualifiers = "de-w390dp-h300dp-xhdpi")
    fun longerWordsStandBelowOnAPhone() = card("card-390-de", 390, below = true)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h300dp-xhdpi")
    fun theLongestWordsFitANarrowPhone() = card("card-320-ru", 320, below = true)
}
