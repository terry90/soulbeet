package org.soulbeet.app.ui

import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyIsDefined
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.platform.app.InstrumentationRegistry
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
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.AlbumFacts
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState
import java.time.Duration
import java.time.Instant

/** The songs on the page of their album. SOULBEET_SCREENSHOT_DIR saves them. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class AlbumTracksTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val done = mutableListOf<String>()
    private val state = mutableStateOf(AppUiState())
    private var clock = 10_000L
    private var whenDecided: (DecisionSong, SongDecision) -> Unit = { _, _ -> }
    private val decisions = SongDecisions(now = { clock }) { song, decision ->
        done += "$decision ${song.trackId}"
        whenDecided(song, decision)
    }

    private fun song(nth: Int, title: String, change: FfiTrack.() -> FfiTrack = { this }) =
        buildFallbackFfiTrack("s$nth", title, "Hollow Pines", "Night Garden", null, (200000 + nth * 13000).toULong())
            .copy(suffix = "flac", bitRate = (900 + nth).toLong(), isLossless = true, albumId = "al-1", artistId = "ar-1")
            .change()

    private val same = listOf("Cold Frame", "Greenhouse Radio", "Moth Lantern", "Wisteria").mapIndexed { nth, title -> song(nth, title) }
    private val mixed = listOf(
        song(0, "Cold Frame") { copy(userRating = 5) },
        song(1, "Greenhouse Radio with a Very Long Name That Goes On (Live at the Botanical Garden)") {
            copy(
                artistName = "Ada Wren and the Winter Orchestra", suffix = "mp3", bitRate = 320, isLossless = false,
                starred = true, userRating = 4,
            )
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
        CompositionLocalProvider(LocalSongDecisions provides decisions) {
            SoulbeetTheme {
                ContainerDetailSheet(
                    detail = detail.value, state = state.value, artAuthority = "test.art", onDismiss = {},
                    onPlayAll = { done += "play all" }, onShuffleAll = { done += "shuffle all" },
                    onPlayIndex = { done += "play $it" }, onTogglePin = { done += "keep offline" },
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

    /** How often the page says [word]. */
    private fun texts(word: String) = compose.onAllNodes(hasText(word)).fetchSemanticsNodes()
        .sumOf { node -> node.config[SemanticsProperties.Text].count { it.text == word } }

    /** A song that waits in Discovery for [left] more. */
    private fun waiting(track: FfiTrack, left: Duration) = FfiDiscoveryTrack(
        id = "d-${track.id}", songId = track.id, artist = track.artistName, title = track.title, album = track.albumName,
        folderPath = null, profileSlug = "balanced", mixSlug = "balanced", status = "pending", createdAt = null,
        expiresAt = Instant.now().plus(left).toString(), reasonJson = null, excludeFromCoreTaste = false, updatedAt = 1L,
    )

    /** The words of the row of [label] with their places, from top to bottom. */
    private fun words(label: String): List<Pair<String, Rect>> = compose.onAllNodes(
        keyIsDefined(GetTextLayoutResult) and hasAnyAncestor(hasContentDescription(label, substring = true)), useUnmergedTree = true,
    ).fetchSemanticsNodes().map { it.config[SemanticsProperties.Text].joinToString() to it.boundsInWindow }

    private fun rowPlaces() = compose.onAllNodes(hasClickAction() and hasContentDescription("track ", substring = true))
        .fetchSemanticsNodes().map { it.boundsInWindow }

    @Test
    fun aFormatIsSharedOnlyIfItIsKnownForEverySong() {
        fun formats(vararg songs: FfiTrack) = AlbumFacts.of("Hollow Pines", songs.toList()).let { facts ->
            facts.format to songs.map(facts::ownFormat)
        }
        val flac = song(0, "a")
        val mp3 = song(1, "b") { copy(suffix = "mp3", bitRate = 320, isLossless = false) }
        val unknown = song(2, "c") { copy(suffix = null) }
        assertEquals("FLAC" to listOf(null, null), formats(flac, flac))
        assertEquals("MP3 320" to listOf(null, null), formats(mp3, mp3))
        assertEquals(null to listOf("FLAC", "MP3 320"), formats(flac, mp3))
        assertEquals(null to listOf("FLAC", null), formats(flac, unknown))
        assertEquals(null to listOf(null, "FLAC"), formats(unknown, flac))
        assertNull(AlbumFacts.of("Hollow Pines", emptyList()).format)
        val ape = List(2) { nth -> song(nth, "d") { copy(suffix = "ape", bitRate = 870L + nth) } }
        assertEquals("APE" to listOf(null, null), formats(*ape.toTypedArray()))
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

    /** A Drop takes the song from the page at once. A second tap at the same place comes to another song. */
    private fun assertASecondTapOnDropPlaysNothing(songs: List<FfiTrack>, next: String) {
        detail.value = detail.value.copy(tracks = songs)
        whenDecided = { song, decision ->
            decisions.begin(song, decision)
            detail.value = detail.value.copy(tracks = detail.value.tracks.filterNot { it.id == song.trackId })
        }
        show()
        val place = inRow("Moth Lantern", "Drop").fetchSemanticsNode().boundsInRoot.center
        fun tap() = compose.onNode(isRoot() and hasAnyDescendant(hasScrollToNodeAction())).performTouchInput { click(place) }
        tap()
        row("Moth Lantern").assertDoesNotExist()
        tap()
        clock += 5_000
        compose.mainClock.advanceTimeBy(5_000)
        assertEquals(listOf("DROP s2"), done)
        // The place does belong to the other song.
        tap()
        compose.runOnIdle { assertEquals(listOf("DROP s2", next), done) }
    }

    @Test
    fun aSecondTapOnDropDoesNotPlayTheSongThatComesUp() =
        assertASecondTapOnDropPlaysNothing(listOf(mixed[2]) + List(14) { nth -> song(nth + 5, "Song $nth") }, "play 0")

    @Test
    fun aSecondTapOnDropDoesNotPlayTheSongBefore() =
        assertASecondTapOnDropPlaysNothing(listOf(mixed[3], mixed[4], mixed[2]), "play 1")

    /** The sheet gets shorter with every song, so the card above the songs comes under the finger. */
    private fun assertASecondTapOnDropPressesNothingInTheCard(songs: Int) {
        val album = List(songs) { nth -> song(nth, "Song $nth") { copy(isDiscovery = nth == 0) } }
        detail.value = detail.value.copy(tracks = album, songCount = songs)
        whenDecided = { song, decision ->
            decisions.begin(song, decision)
            detail.value = detail.value.copy(tracks = detail.value.tracks.filterNot { it.id == song.trackId })
        }
        show()
        val place = inRow("Song 0", "Drop").fetchSemanticsNode().boundsInRoot.center
        fun tap() {
            compose.onNode(isRoot() and hasAnyDescendant(hasScrollToNodeAction())).performTouchInput { click(place) }
            compose.waitForIdle()
        }
        fun menus() = compose.onAllNodes(isPopup()).fetchSemanticsNodes().size
        tap()
        row("Song 0").assertDoesNotExist()
        tap()
        assertEquals(listOf("DROP s0") to 0, done to menus())
        clock += 1_000
        // The place does belong to a button of the card.
        tap()
        assertTrue("$done", done.last() == "keep offline" || menus() == 1)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aSecondTapOnDropPressesNothingInTheCardAt320() = assertASecondTapOnDropPressesNothingInTheCard(3)

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h800dp-xhdpi")
    fun aSecondTapOnDropPressesNothingInTheCardAt360() = assertASecondTapOnDropPressesNothingInTheCard(5)

    @Test
    fun aSecondTapOnDropPressesNothingInTheCardAt390() = assertASecondTapOnDropPressesNothingInTheCard(5)

    @Test
    @Config(sdk = [34], qualifiers = "en-w412dp-h915dp-xhdpi")
    fun aSecondTapOnDropPressesNothingInTheCardAt412() = assertASecondTapOnDropPressesNothingInTheCard(5)

    private val card = listOf("Play" to "play all", "Shuffle" to "shuffle all", "Keep offline" to "keep offline")

    private fun inCard(name: String) = compose.onNode(hasClickAction() and (hasText(name) or hasContentDescription(name)))

    private fun showAfterADrop() {
        detail.value = detail.value.copy(tracks = mixed)
        whenDecided = { song, decision -> decisions.begin(song, decision) }
        show()
        inRow("Moth Lantern", "Drop").performClick()
    }

    @Test
    fun afterADecisionTheRowsTakeNoTapsForAMoment() {
        showAfterADrop()
        row("Low Water").performClick()
        inRow("Low Water", "Favorite").performClick()
        inRow("Low Water", "Track options").performClick()
        compose.runOnIdle { assertEquals(listOf("DROP s2"), done) }
        compose.onNodeWithText("Play next", ignoreCase = true).assertDoesNotExist()
        clock += 1_000
        inRow("Low Water", "Track options").performClick()
        compose.onNodeWithText("Play next", ignoreCase = true).assertExists()
    }

    @Test
    fun afterADecisionTheButtonsOfTheCardTakeNoTapsForAMoment() {
        showAfterADrop()
        for ((name, _) in card) inCard(name).performClick()
        inCard("Album actions").performClick()
        compose.runOnIdle { assertEquals(listOf("DROP s2"), done) }
        compose.onNodeWithText("Share album", ignoreCase = true).assertDoesNotExist()
        clock += 1_000
        for ((name, does) in card) {
            inCard(name).performClick()
            compose.runOnIdle { assertEquals(does, done.last()) }
        }
        inCard("Album actions").performClick()
        compose.onNodeWithText("Share album", ignoreCase = true).assertExists()
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun afterADecisionTheButtonsOfTheCardTakeKeysAtOnce() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        showAfterADrop()
        for ((name, does) in card) {
            inCard(name).requestFocus().performKeyInput { pressKey(Key.Enter) }
            compose.runOnIdle { assertEquals(does, done.last()) }
        }
        inCard("Album actions").requestFocus().performKeyInput { pressKey(Key.Enter) }
        compose.onNodeWithText("Share album", ignoreCase = true).assertExists()
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun afterADecisionTheRowsTakeKeysAtOnce() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        showAfterADrop()
        row("Low Water").requestFocus().performKeyInput { pressKey(Key.Enter) }
        compose.runOnIdle { assertEquals(listOf("DROP s2", "play 4"), done) }
    }

    @Test
    fun aSongThatLeavesSoonSaysSo() {
        val songs = mixed.map { it.copy(isDiscovery = it.id == "s1" || it.id == "s2" || it.id == "s3") }
        detail.value = detail.value.copy(tracks = songs)
        state.value = AppUiState(
            discoveryTracks = listOf(
                waiting(songs[1], Duration.ofDays(10)), waiting(songs[2], Duration.ofHours(50)), waiting(songs[3], Duration.ofHours(5)),
            ),
        )
        show()
        compose.saveScreen("album-leaves-soon")
        fun says(title: String) = words(title).map { it.first }.filter { "left" in it || "Expires" in it }
        assertEquals(listOf("2d left"), says("Moth Lantern"))
        assertEquals(listOf("Expires today"), says("Wisteria"))
        for (title in listOf("Cold Frame", "Greenhouse Radio", "Low Water")) assertEquals(emptyList<String>(), says(title))
    }

    private fun assertKeepingMovesNothing(picture: String) {
        val songs = mixed.map {
            if (it.id == "s2") it.copy(title = "Moth Lantern in the Greenhouse at Night (Live)", userRating = 3) else it
        }
        detail.value = detail.value.copy(tracks = songs)
        state.value = AppUiState(discoveryTracks = listOf(waiting(songs[2], Duration.ofHours(50))))
        show()
        val dots = inRow("Moth Lantern", "Track options").getUnclippedBoundsInRoot()
        assertEquals(inRow("Wisteria", "Track options").getUnclippedBoundsInRoot().right, dots.right)
        val keep = inRow("Moth Lantern", "Keep").getUnclippedBoundsInRoot()
        val (rows, words) = rowPlaces() to words("Moth Lantern")
        assertEquals(1, texts("2d left"))
        compose.runOnIdle {
            detail.value = detail.value.copy(tracks = songs.map { it.copy(isDiscovery = false) })
            state.value = AppUiState()
        }
        compose.saveScreen(picture)
        assertEquals(rows, rowPlaces())
        assertEquals(words, words("Moth Lantern"))
        assertEquals(0, texts("2d left"))
        assertEquals(dots, inRow("Moth Lantern", "Track options").getUnclippedBoundsInRoot())
        assertEquals(keep, inRow("Moth Lantern", "Favorite").getUnclippedBoundsInRoot())
    }

    @Test
    fun nothingMovesWhenADiscoverySongIsKept() = assertKeepingMovesNothing("album-kept")

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesOnTheSmallestPhoneWhenADiscoverySongIsKept() = assertKeepingMovesNothing("album-kept-320")

    @Test
    fun aDropDoesNotChangeTheNumbersOfTheOtherSongs() {
        val album = mixed.mapIndexed { nth, track -> track.copy(trackNumber = nth + 3L, discNumber = 1) }
        detail.value = detail.value.copy(tracks = album)
        show()
        fun numbers() = album.map { track -> words(track.title.take(10)).firstOrNull()?.first }
        assertEquals(listOf("3", "4", "5", "6", "7"), numbers())
        row("Play track 7, Low Water").assertExists()
        compose.runOnIdle { detail.value = detail.value.copy(tracks = album - album[2]) }
        assertEquals(listOf("3", "4", null, "6", "7"), numbers())
        row("Play track 7, Low Water").performClick()
        compose.runOnIdle { assertEquals(listOf("play 3"), done) }
        // Two discs, two songs with one number, a song without one: the place on the page.
        for (other in listOf(
            album.map { if (it.id == "s4") it.copy(discNumber = 2) else it },
            album.map { if (it.id == "s4") it.copy(trackNumber = 3) else it },
            album.map { if (it.id == "s4") it.copy(trackNumber = null) else it },
        )) {
            compose.runOnIdle { detail.value = detail.value.copy(tracks = other) }
            assertEquals(listOf("1", "2", "3", "4", "5"), numbers())
        }
    }

    private fun assertTitlesStandOnOneLine(textSize: Float, songs: Int) {
        RuntimeEnvironment.setFontScale(textSize)
        val album = List(songs) { nth -> song(nth, "Song ${nth + 1}.") }
        detail.value = detail.value.copy(tracks = album)
        show()
        fun left(nth: Int): Dp {
            val title = hasText("Song $nth.")
            compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasAnyDescendant(title) or title)
            return compose.onNode(title, useUnmergedTree = true).getUnclippedBoundsInRoot().left
        }
        val lefts = listOf(1, 9, 10, songs).associateWith(::left)
        assertEquals("$lefts", 1, lefts.values.toSet().size)
        for (isPlaying in listOf(true, false)) {
            compose.runOnIdle {
                state.value = AppUiState(playback = MediaPlaybackUiState(currentTrackId = album.last().id, isPlaying = isPlaying))
            }
            assertEquals(lefts[1], left(songs))
        }
    }

    @Test fun titlesStandOnOneLine() = assertTitlesStandOnOneLine(1f, songs = 12)

    @Test fun titlesStandOnOneLineInALongAlbumWithLargerText() = assertTitlesStandOnOneLine(1.3f, songs = 100)

    @Test fun titlesStandOnOneLineWithTwiceTheTextSize() = assertTitlesStandOnOneLine(2f, songs = 12)

    @Test
    fun aSongThatIsNotOnThePhoneSaysSoWithoutTheServer() {
        state.value = AppUiState(config = PersistedAppConfig(offlineOnly = true), offlineTrackIds = setOf("s0"))
        show()
        compose.saveScreen("album-offline")
        row("Track 3, Moth Lantern by Hollow Pines is not cached offline").assertIsNotEnabled()
        row("Play track 1, Cold Frame").assertExists()
        assertEquals(3, compose.onAllNodes(hasTestTag("NotOnThisPhone"), useUnmergedTree = true).fetchSemanticsNodes().size)
        // The row has said it.
        assertEquals(0, compose.onAllNodes(hasContentDescription("Not cached offline"), useUnmergedTree = true).fetchSemanticsNodes().size)
    }

    @Test
    fun aSongThatIsNotOnThePhoneShowsTheCloudInThePlaceOfItsRating() {
        detail.value = detail.value.copy(tracks = mixed)
        state.value = AppUiState(config = PersistedAppConfig(offlineOnly = true), offlineTrackIds = setOf("s0"))
        show()
        val rated = hasContentDescription("Rated", substring = true)
        compose.onNode(rated and hasAnyAncestor(hasContentDescription("Cold Frame", substring = true)), useUnmergedTree = true).assertExists()
        assertEquals(1, compose.onAllNodes(rated, useUnmergedTree = true).fetchSemanticsNodes().size)
    }

    @Test
    fun whatASongSaysInItsRowBelongsToTheRow() {
        detail.value = detail.value.copy(tracks = mixed)
        show()
        compose.onNodeWithText("MP3 320").assert(hasClickAction() and hasText("03:33") and hasText("Ada Wren and the Winter Orchestra"))
    }

    @Test
    fun aYearThatIsNotKnownIsLeftOut() {
        detail.value = detail.value.copy(year = 0)
        show()
        assertEquals(0, texts("0"))
        assertEquals(1, texts("4 tracks"))
    }

    /** From the title of the album to its buttons and its songs. */
    private fun assertTheSongsTakeTheirPlace(textSize: Float) {
        RuntimeEnvironment.setFontScale(textSize)
        val album = detail.value
        fun waits() = album.copy(tracks = emptyList(), songCount = same.size, isLoading = true)
        detail.value = waits()
        show()
        compose.saveScreen("album-rows-loading-$textSize")
        fun play() = compose.onNode(hasClickAction() and hasText("Play")).getUnclippedBoundsInRoot()
        // How many lines a title takes is not known before it is there.
        val short = same.map { it.copy(title = it.title.substringBefore(' ')) }
        val mp3 = short.map { it.copy(suffix = "mp3", bitRate = 320, isLossless = false) }
        for (songs in listOf(short, mp3)) {
            compose.runOnIdle { detail.value = waits() }
            compose.onNodeWithContentDescription("Loading tracks...").assertExists()
            val before = play()
            compose.runOnIdle { detail.value = album.copy(tracks = songs) }
            assertEquals(before, play())
        }
    }

    @Test fun theSongsTakeThePlaceThatWasHeldForThem() = assertTheSongsTakeTheirPlace(1f)

    @Test fun theSongsTakeTheirPlaceWithLargerText() = assertTheSongsTakeTheirPlace(1.3f)

    @Test fun theSongsTakeTheirPlaceWithTwiceTheTextSize() = assertTheSongsTakeTheirPlace(2f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theSongsTakeTheirPlaceOnTheSmallestPhone() = assertTheSongsTakeTheirPlace(1f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theSongsTakeTheirPlaceOnTheSmallestPhoneWithTwiceTheTextSize() = assertTheSongsTakeTheirPlace(2f)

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
            compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasContentDescription(label, substring = true))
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

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theRowsFitTheSmallestPhoneWithTwiceTheTextSize() {
        RuntimeEnvironment.setFontScale(2f)
        assertRowsFit(320, "album-rows-320-double")
    }

    /** The page is set again after each turn, so this says nothing about whether the app keeps it open. */
    private fun assertTheLastSongCanBeReachedOnItsSide() {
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
    fun onAPhoneOnItsSideTheLastSongAndItsMenuCanBeReached() = assertTheLastSongCanBeReachedOnItsSide()

    @Test
    fun onAPhoneOnItsSideTheLastSongAndItsMenuCanBeReachedWithTwiceTheTextSize() {
        RuntimeEnvironment.setFontScale(2f)
        assertTheLastSongCanBeReachedOnItsSide()
    }
}
