package org.soulbeet.app.ui

import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyIsDefined
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.AlbumFacts
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState

/** The songs on the page of their album. SOULBEET_SCREENSHOT_DIR saves them. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class AlbumTracksTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val done = mutableListOf<String>()
    private val state = mutableStateOf(AppUiState())

    private fun song(nth: Int, title: String, change: FfiTrack.() -> FfiTrack = { this }) =
        buildFallbackFfiTrack("s$nth", title, "Hollow Pines", "Night Garden", null, (200000 + nth * 13000).toULong())
            .copy(suffix = "flac", bitRate = (900 + nth).toLong(), albumId = "al-1", artistId = "ar-1")
            .change()

    private val same = listOf("Cold Frame", "Greenhouse Radio", "Moth Lantern", "Wisteria").mapIndexed { nth, title -> song(nth, title) }
    private val mixed = listOf(
        song(0, "Cold Frame") { copy(userRating = 5) },
        song(1, "Greenhouse Radio with a Very Long Name That Goes On (Live at the Botanical Garden)") {
            copy(artistName = "Ada Wren and the Winter Orchestra", suffix = "mp3", bitRate = 320, starred = true, userRating = 4)
        },
        song(2, "Moth Lantern") { copy(isDiscovery = true) },
        song(3, "Wisteria"),
        song(4, "Low Water"),
    )
    private val detail = mutableStateOf(
        ContainerDetailUi(
            id = "al-1", kind = ContainerKind.ALBUM, title = "Night Garden", subtitle = "Hollow Pines · 2016",
            artist = "Hollow Pines", year = 2016, coverArtId = null, pinTarget = FfiPinTarget.Album("al-1"),
            isPinned = false, tracks = same,
        ),
    )

    @Composable
    private fun Page() {
        val decisions = remember { SongDecisions { song, decision -> done += "$decision ${song.trackId}" } }
        CompositionLocalProvider(LocalSongDecisions provides decisions) {
            SoulbeetTheme {
                ContainerDetailSheet(
                    detail = detail.value, state = state.value, artAuthority = "test.art", onDismiss = {},
                    onPlayAll = {}, onPlayIndex = { done += "play $it" }, onTogglePin = {},
                    onAddToPlaylist = {}, onShareTrack = {}, onShareAlbum = {},
                    onRemoveFromPlaylist = {}, onRemoveFromLibrary = { done += "remove ${it.id}" },
                    onRenamePlaylist = { _, _ -> }, onDeletePlaylist = { false },
                    onPlayNextTrack = {}, onAddTrackToQueue = {}, onStartTrackRadio = {}, onSoundProfileTrack = {},
                    onGoToTrackAlbum = {}, onGoToTrackArtist = {},
                )
            }
        }
    }

    private fun show() {
        Settings.Global.putFloat(
            RuntimeEnvironment.getApplication().contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f,
        )
        compose.setContent { Page() }
        compose.focusSheet()
    }

    private fun row(label: String) = compose.onNode(hasClickAction() and hasContentDescription(label, substring = true))

    private fun inRow(label: String, name: String) =
        compose.onNode(hasClickAction() and hasContentDescription(name) and hasAnyAncestor(hasContentDescription(label, substring = true)))

    private fun texts(word: String) = compose.onAllNodes(hasText(word), useUnmergedTree = true).fetchSemanticsNodes().size

    @Test
    fun aFormatIsSharedOnlyIfItIsKnownForEverySong() {
        fun formats(vararg songs: FfiTrack) = AlbumFacts.of("Hollow Pines", songs.toList()).let { facts ->
            facts.format to songs.map(facts::ownFormat)
        }
        val flac = song(0, "a")
        val mp3 = song(1, "b") { copy(suffix = "mp3", bitRate = 320) }
        val unknown = song(2, "c") { copy(suffix = null) }
        assertEquals("FLAC" to listOf(null, null), formats(flac, flac))
        assertEquals("MP3 320" to listOf(null, null), formats(mp3, mp3))
        assertEquals(null to listOf("FLAC", "MP3 320"), formats(flac, mp3))
        assertEquals(null to listOf("FLAC", null), formats(flac, unknown))
        assertEquals(null to listOf(null, "FLAC"), formats(unknown, flac))
        assertNull(AlbumFacts.of("Hollow Pines", emptyList()).format)
    }

    @Test
    fun theLengthOfAnAlbumIsSaidOnlyIfEverySongHasOne() {
        val known = AlbumFacts.of("Hollow Pines", same)
        assertEquals(same.sumOf { it.durationSecs }, known.lengthSecs)
        assertNull(AlbumFacts.of("Hollow Pines", same + song(5, "x") { copy(durationSecs = 0) }).lengthSecs)
        assertNull(AlbumFacts.of("Hollow Pines", emptyList()).lengthSecs)
    }

    @Test
    fun onlyAnotherArtistIsAGuest() {
        val facts = AlbumFacts.of(" Hollow Pines ", same)
        assertNull(facts.guest(song(0, "a") { copy(artistName = "hollow pines") }))
        assertNull(facts.guest(song(0, "a") { copy(artistName = " ") }))
        assertEquals("Ada Wren", facts.guest(song(0, "a") { copy(artistName = "Ada Wren") }))
    }

    @Test
    fun whatAllSongsShareStandsAboveThemOnce() {
        show()
        compose.saveScreen("album-same")
        assertEquals(1, texts("Hollow Pines"))
        assertEquals(1, texts("FLAC"))
        assertEquals(1, texts("2016"))
        assertEquals(1, texts("4 tracks"))
    }

    @Test
    fun aRowSaysWhatIsDifferent() {
        detail.value = detail.value.copy(tracks = mixed, year = null)
        show()
        compose.saveScreen("album-mixed")
        assertEquals(1, texts("Hollow Pines"))
        assertEquals(1, texts("Ada Wren and the Winter Orchestra"))
        assertEquals(1, texts("MP3 320"))
        assertEquals(mixed.size - 1, texts("FLAC"))
        assertEquals(0, texts("null"))
    }

    @Test
    fun aRowNamesItsNumberTitleArtistAndWhatThePlayerDoesWithIt() {
        show()
        row("Play track 3, Moth Lantern by Hollow Pines").performClick()
        compose.runOnIdle { assertEquals(listOf("play 2"), done) }
        val title = { compose.onNodeWithText("Moth Lantern", useUnmergedTree = true).getUnclippedBoundsInRoot() }
        val before = title()
        assertEquals(52.dp, before.left)
        compose.runOnIdle { state.value = AppUiState(playback = MediaPlaybackUiState(currentTrackId = "s2", isPlaying = true)) }
        row("Now playing track 3, Moth Lantern by Hollow Pines").assertExists()
        compose.saveScreen("album-playing")
        assertEquals(before, title())
        compose.runOnIdle { state.value = AppUiState(playback = MediaPlaybackUiState(currentTrackId = "s2")) }
        row("Paused, track 3, Moth Lantern by Hollow Pines").assertExists()
        compose.saveScreen("album-paused")
        assertEquals(before, title())
    }

    @Test
    fun aDiscoverySongIsDroppedOrKeptAndNeverRemovedFromTheLibrary() {
        detail.value = detail.value.copy(tracks = mixed)
        show()
        inRow("Moth Lantern", "Drop").performClick()
        inRow("Moth Lantern", "Keep").performClick()
        inRow("Moth Lantern", "Favorite").assertDoesNotExist()
        inRow("Wisteria", "Favorite").performClick()
        inRow("Wisteria", "Drop").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("DROP s2", "KEEP s2", "FAVORITE s3"), done) }
        val remove = "Remove from library"
        inRow("Moth Lantern", "Track options").performClick()
        compose.saveScreen("album-menu-discovery")
        compose.onNode(hasText("Play next", ignoreCase = true) and hasAnyAncestor(isPopup())).assertExists().performClick()
        compose.onNode(hasText(remove, ignoreCase = true)).assertDoesNotExist()
        inRow("Wisteria", "Track options").performClick()
        compose.onNode(hasText(remove, ignoreCase = true)).performClick()
        compose.runOnIdle { assertEquals("remove s3", done.last()) }
    }

    @Test
    fun nothingMovesWhenADiscoverySongIsKept() {
        detail.value = detail.value.copy(tracks = mixed)
        show()
        val dots = inRow("Moth Lantern", "Track options").getUnclippedBoundsInRoot()
        assertEquals(inRow("Wisteria", "Track options").getUnclippedBoundsInRoot().right, dots.right)
        assertEquals(390.dp, dots.right)
        val keep = inRow("Moth Lantern", "Keep").getUnclippedBoundsInRoot()
        compose.runOnIdle {
            detail.value = detail.value.copy(tracks = mixed.map { it.copy(isDiscovery = false) })
        }
        assertEquals(dots, inRow("Moth Lantern", "Track options").getUnclippedBoundsInRoot())
        assertEquals(keep, inRow("Moth Lantern", "Favorite").getUnclippedBoundsInRoot())
    }

    @Test
    fun aSongThatIsNotOnThePhoneSaysSoWithoutTheServer() {
        state.value = AppUiState(config = PersistedAppConfig(offlineOnly = true), offlineTrackIds = setOf("s0"))
        show()
        compose.saveScreen("album-offline")
        row("Track 3, Moth Lantern by Hollow Pines is not cached offline").assertIsNotEnabled()
        row("Play track 1, Cold Frame").assertExists()
        assertEquals(
            3,
            compose.onAllNodes(hasContentDescription("Not cached offline"), useUnmergedTree = true).fetchSemanticsNodes().size,
        )
    }

    @Test
    fun theSongsTakeThePlaceThatWasHeldForThem() {
        val album = detail.value
        detail.value = album.copy(tracks = emptyList(), songCount = same.size, isLoading = true)
        show()
        compose.saveScreen("album-rows-loading")
        compose.onNodeWithContentDescription("Loading tracks...").assertExists()
        val play = compose.onNode(hasClickAction() and hasText("Play")).getUnclippedBoundsInRoot()
        compose.runOnIdle { detail.value = album }
        assertEquals(play, compose.onNode(hasClickAction() and hasText("Play")).getUnclippedBoundsInRoot())
    }

    /** A title has two lines before it is cut, no line under it is, and every button keeps its size. */
    private fun assertRowsFit(width: Int, picture: String) {
        detail.value = detail.value.copy(tracks = mixed)
        show()
        compose.saveScreen(picture)
        val shown = compose.onAllNodes(keyIsDefined(GetTextLayoutResult), useUnmergedTree = true)
        for (index in 0 until shown.fetchSemanticsNodes().size) {
            val layouts = mutableListOf<TextLayoutResult>()
            shown[index].performSemanticsAction(GetTextLayoutResult) { it(layouts) }
            val text = layouts.single()
            val word = text.layoutInput.text.text
            if (mixed.any { it.title == word }) continue
            val whole = (0 until text.lineCount).none { text.isLineEllipsized(it) || text.getLineRight(it) > text.size.width + 1f }
            assertTrue("$word is cut", whole)
        }
        for (track in mixed) {
            val label = track.title
            row(label).performScrollTo()
            val texts = compose.onAllNodes(
                keyIsDefined(GetTextLayoutResult) and hasAnyAncestor(hasContentDescription(label, substring = true)),
                useUnmergedTree = true,
            )
            for (index in 0 until texts.fetchSemanticsNodes().size) {
                val layouts = mutableListOf<TextLayoutResult>()
                texts[index].performSemanticsAction(GetTextLayoutResult) { it(layouts) }
                val text = layouts.single()
                val word = text.layoutInput.text.text
                for (line in 0 until text.lineCount) {
                    if (word == track.title && line == 1) continue
                    assertTrue("$word is cut", !text.isLineEllipsized(line) && text.getLineRight(line) <= text.size.width + 1f)
                }
                val bounds = texts[index].getUnclippedBoundsInRoot()
                // The dot that would begin a line stands outside its edge, where nothing is drawn.
                if (texts[index].fetchSemanticsNode().boundsInRoot.isEmpty) {
                    assertEquals("·", word)
                    continue
                }
                // The number starts where the cover above it does.
                if (index == 0) assertEquals(16.dp, bounds.left) else assertTrue("$word: $bounds", bounds.left >= 52.dp)
                assertTrue("$word: $bounds", bounds.right <= width.dp)
            }
            val dots = inRow(label, compose.activity.getString(R.string.android_comp_track_options_cd)).getUnclippedBoundsInRoot()
            assertEquals(48f, dots.width.value, 0.6f)
            assertEquals(48f, dots.height.value, 0.6f)
            assertEquals(width.toFloat(), dots.right.value, 0.6f)
        }
    }

    @Test
    fun theRowsFitAPhone() = assertRowsFit(390, "album-rows-390")

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theRowsFitTheSmallestPhone() = assertRowsFit(320, "album-rows-320")

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theRowsFitTheSmallestPhoneInRussian() = assertRowsFit(320, "album-rows-320-ru")

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theRowsFitTheSmallestPhoneInGerman() = assertRowsFit(320, "album-rows-320-de")

    @Test
    fun theRowsFitWithLargeText() {
        RuntimeEnvironment.setFontScale(1.5f)
        assertRowsFit(390, "album-rows-large")
    }

    private fun assertTurningKeepsThePage() {
        detail.value = detail.value.copy(tracks = mixed)
        show()
        val last = hasClickAction() and hasContentDescription("Low Water", substring = true)
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(last)
        for (way in listOf("w844dp-h390dp-land", "w390dp-h844dp-port")) {
            RuntimeEnvironment.setQualifiers("+$way")
            compose.activityRule.scenario.recreate()
            compose.runOnUiThread { compose.activity.setContent { Page() } }
            compose.focusSheet()
            compose.onNode(hasScrollToNodeAction()).performScrollToNode(last)
            compose.onNode(last).assertIsDisplayed()
            inRow("Low Water", "Track options").performClick()
            // On its side the phone has no room for the menu beside the dots, and it is a sheet.
            compose.onNodeWithText("Play next", ignoreCase = true).assertExists()
        }
        assertEquals(emptyList<String>(), done)
    }

    @Test
    fun turningThePhoneKeepsThePageOfTheAlbum() = assertTurningKeepsThePage()

    @Test
    fun turningThePhoneKeepsThePageOfTheAlbumWithTwiceTheTextSize() {
        RuntimeEnvironment.setFontScale(2f)
        assertTurningKeepsThePage()
    }
}
