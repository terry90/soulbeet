package org.soulbeet.app.ui

import android.provider.Settings
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher.Companion.keyIsDefined
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.core.view.children
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDeletionUi
import org.soulbeet.app.AlbumEditionsUi
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.MixDetailUi
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.AlbumEditionUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.AlbumDeleteGuardSheet
import org.soulbeet.app.ui.components.DailyMixSleeveCard
import org.soulbeet.app.ui.components.LocalPageEnd
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.forPlaylist
import org.soulbeet.app.ui.screens.AlbumEditionsSheet
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.app.ui.screens.MixDetailSheet
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PinDownloadPhase

private const val OFFLINE = "Offline only is on."

/** The buttons and menus of an album, a playlist and a mix. SOULBEET_SCREENSHOT_DIR saves them. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class CollectionSheetsTest {
    @get:Rule val compose = createComposeRule()

    private val done = mutableListOf<String>()
    private val state = mutableStateOf(AppUiState())
    private val tracks = listOf("Cold Frame", "Greenhouse Radio", "Moth Lantern", "Wisteria", "Low Water", "Glasshouse")
        .mapIndexed { nth, title -> buildFallbackFfiTrack("s$nth", title, "Hollow Pines", "Night Garden", null, 252000uL) }
    private val album = ContainerDetailUi(
        id = "al-1", kind = ContainerKind.ALBUM, title = "Night Garden", subtitle = "Hollow Pines · 2016",
        artist = "Hollow Pines", coverArtId = null, pinTarget = FfiPinTarget.Album("al-1"), isPinned = false,
        tracks = tracks,
    )
    private val playlist = album.copy(
        id = "pl-1", kind = ContainerKind.USER_PLAYLIST, title = "Slow Evenings", subtitle = "6 tracks",
        artist = "", comment = "Quiet songs for late hours", pinTarget = FfiPinTarget.Playlist("pl-1"),
    )
    private val detail = mutableStateOf(album)

    private fun show(content: @Composable () -> Unit) {
        // The sleeve of a mix moves until its sheet closes.
        Settings.Global.putFloat(
            RuntimeEnvironment.getApplication().contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f,
        )
        compose.setContent {
            CompositionLocalProvider(LocalSongDecisions provides decisions) { SoulbeetTheme { content() } }
        }
        compose.focusSheet()
    }

    private fun showContainer() = show {
        ContainerDetailSheet(
            detail = detail.value, state = state.value, artAuthority = "test.art", onDismiss = {},
            onPlayAll = { done += "play" }, onShuffleAll = { done += "shuffle" }, onPlayIndex = {},
            onTogglePin = { done += "keep" }, onKeepOffline = { done += "rest" },
            onRemoveOfflineCopy = { done += "remove copy" },
            onAddToPlaylist = {}, onShareTrack = {}, onShareAlbum = { done += "share ${it.id}" },
            onRemoveFromPlaylist = {}, onRemoveFromLibrary = {}, onRenamePlaylist = { _, _ -> },
            onDeletePlaylist = { false }, onDeleteAlbum = { done += "delete" }, onAddAllToQueue = { done += "queue" },
            onAddAllToPlaylist = { done += "playlist" }, onOpenEditions = { done += "editions" },
            onDuplicatePlaylist = { done += "duplicate" },
            onPlayNextTrack = {}, onAddTrackToQueue = {}, onStartTrackRadio = {}, onSoundProfileTrack = {},
            onGoToTrackAlbum = {}, onGoToTrackArtist = {},
        )
    }

    private fun named(name: String) = compose.onNode(hasClickAction() and (hasText(name) or hasContentDescription(name)))

    private fun open(dots: String, picture: String? = null) {
        named(dots).performClick()
        compose.waitForIdle()
        picture?.let(compose::saveScreen)
    }

    /** What the open menu says, from top to bottom, with what is off marked. */
    private fun entries(): List<String> =
        compose.onAllNodes(hasClickAction() and hasAnyAncestor(isPopup())).fetchSemanticsNodes()
            .sortedBy { it.positionInRoot.y }
            .map { node ->
                val text = node.config[SemanticsProperties.Text].joinToString()
                if (SemanticsProperties.Disabled in node.config) "($text)" else text
            }

    private fun pick(entry: String, dots: String, does: String) {
        open(dots)
        named(entry).performClick()
        compose.runOnIdle { assertEquals(entry, does, done.last()) }
    }

    @Test
    fun theMenuOfAnAlbumHasTheEntriesOfTheWebsiteInTheirOrder() {
        showContainer()
        compose.saveScreen("album")
        open("Album actions", "album-menu")
        assertEquals(listOf("Add to Queue", "Add to Playlist", "Share Album", "Editions", "Delete Album"), entries())
        named("Add to Queue").performClick()
        pick("Add to Playlist", "Album actions", "playlist")
        pick("Share Album", "Album actions", "share al-1")
        pick("Editions", "Album actions", "editions")
        pick("Delete Album", "Album actions", "delete")
        assertEquals(listOf("queue", "playlist", "share al-1", "editions", "delete"), done)
        named("Play").performClick()
        named("Shuffle").performClick()
        named("Keep offline").performClick()
        compose.runOnIdle { assertEquals(listOf("play", "shuffle", "keep"), done.takeLast(3)) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun theMenuIsASheetOnAPhoneHeldSideways() {
        showContainer()
        open("Album actions", "album-menu-sheet")
        val entry = named("Delete Album").fetchSemanticsNode()
        val window = entry.root!!.semanticsOwner.rootSemanticsNode
        assertEquals("the sheet names the album", 1, window.words().count { it == "Night Garden" })
        assertTrue(entry.boundsInRoot.bottom <= window.boundsInRoot.bottom - 16 * 2)
    }

    private fun SemanticsNode.words(): List<String> =
        config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } + children.flatMap { it.words() }

    @Test
    fun theMenuOfTheLastSongAboveThePlayerDoesNotCoverIt() {
        val playing = state.value.copy(playback = MediaPlaybackUiState(currentTrackId = "s1", title = "Greenhouse Radio", artist = "Hollow Pines"))
        show {
            Scaffold(
                bottomBar = {
                    StudioBottomPanel(AppTab.LIBRARY, {}, "test.art", null, showPlayer = true) { tint ->
                        MiniPlayer(
                            playing, MutableStateFlow(45_000L), "test.art", onExpand = {}, onOpenConnect = {}, onTogglePlayPause = {}, onRecover = {},
                            onSeekTo = {}, onSkipNext = {}, onSkipPrevious = {}, onArtworkTint = tint,
                        )
                    }
                },
            ) { padding ->
                CompositionLocalProvider(LocalPageEnd provides padding.calculateBottomPadding()) {
                    Column(Modifier.fillMaxSize().padding(padding), Arrangement.Bottom) {
                        (tracks + tracks.take(4)).forEach {
                            TrackRow(
                                it.title, it.artistName, 252L, null, "test.art", onClick = {}, onAddToPlaylistClick = {},
                                onPlayNextClick = {}, onAddToQueueClick = {}, onStartRadioClick = {}, onGoToAlbumClick = {}, onGoToArtistClick = {},
                            )
                        }
                    }
                }
            }
        }
        compose.onAllNodes(hasClickAction() and hasContentDescription("Track options")).onLast().performClick()
        compose.saveScreen("song-menu-player")
        val player = compose.onNodeWithTag("StudioBottomPanel", useUnmergedTree = true).fetchSemanticsNode().boundsInWindow
        compose.runOnIdle {
            val menu = WindowInspector.getGlobalWindowViews().last()
            val top = (menu.layoutParams as WindowManager.LayoutParams).y
            assertTrue("$top + ${menu.height}, player at ${player.top}", top > 0 && top + menu.height <= player.top)
        }
    }

    @Test
    fun theMenuOfTheLowestSongStaysInsideTheWindow() {
        showContainer()
        compose.onAllNodes(hasClickAction() and hasContentDescription("Track options")).onLast().performClick()
        compose.saveScreen("song-menu-low")
        compose.runOnIdle {
            val windows = WindowInspector.getGlobalWindowViews()
            val screen = windows.maxOf { it.height }
            val menu = windows.last()
            val top = (menu.layoutParams as WindowManager.LayoutParams).y
            assertTrue("$top + ${menu.height} in $screen", top > 0 && menu.height > 0 && top + menu.height < screen)
        }
    }

    /** Every word of the row and of the open menu is whole and inside the page. */
    private fun assertAlbumFits(width: Int, picture: String) {
        showContainer()
        compose.saveScreen("album-$picture")
        open(RuntimeEnvironment.getApplication().getString(R.string.android_library_album_actions_cd), "album-menu-$picture")
        assertEquals(5, entries().size)
        val words = compose.onAllNodes(hasAnyAncestor(isPopup()) and keyIsDefined(GetTextLayoutResult), true)
        for (index in 0 until words.fetchSemanticsNodes().size) {
            val layouts = mutableListOf<TextLayoutResult>()
            words[index].performSemanticsAction(GetTextLayoutResult) { it(layouts) }
            val word = layouts.single()
            assertEquals(1, word.lineCount)
            assertTrue(word.layoutInput.text.text, word.getLineRight(0) <= word.size.width + 1f && !word.isLineEllipsized(0))
            val bounds = words[index].getUnclippedBoundsInRoot()
            assertTrue("$bounds", bounds.left >= 0.dp && bounds.right <= (width - 32).dp)
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun germanFitsTheSmallestPhone() = assertAlbumFits(320, "de-320")

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun russianFitsTheSmallestPhone() = assertAlbumFits(320, "ru-320")

    @Test
    @Config(sdk = [34], qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun russianFitsAPhone() = assertAlbumFits(390, "ru")

    @Test
    fun withoutTheServerAnAlbumCanStillBeQueuedButNotSharedOrDeleted() {
        state.value = AppUiState(config = PersistedAppConfig(offlineOnly = true))
        showContainer()
        open("Album actions", "album-menu-offline")
        assertEquals(
            listOf("Add to Queue", "Add to Playlist", "(Share Album, $OFFLINE)", "(Editions, $OFFLINE)", "(Delete Album, $OFFLINE)"),
            entries(),
        )
    }

    @Test
    fun everyEntryOfAPlaylistOrMixThatIsOffSaysWhy() {
        state.value = AppUiState(config = PersistedAppConfig(offlineOnly = true))
        detail.value = playlist
        showContainer()
        open("Playlist actions", "playlist-menu-offline")
        assertEquals(listOf("(Rename / Edit, $OFFLINE)", "(Duplicate, $OFFLINE)", "(Delete Playlist, $OFFLINE)"), entries())
    }

    @Test
    fun anEmptyPlaylistCannotBeCopied() {
        detail.value = playlist.copy(tracks = emptyList())
        showContainer()
        open("Playlist actions", "playlist-menu-empty")
        assertEquals("(Duplicate, No tracks in this playlist.)", entries()[1])
    }

    @Test
    fun onlyTheSongsOfTheLibraryGoIntoAPlaylistAndTheMenuSaysSo() {
        val only = "Only songs in your library"
        val none = "None of these songs are in your library yet"
        val staged = tracks.map { it.copy(isDiscovery = true, isSeasonal = true) }
        assertEquals(tracks.drop(1).map { it.id }, fromMix.forPlaylist())
        assertEquals(emptyList<String>(), staged.forPlaylist())

        mixDetail.value = MixDetailUi(mix, fromMix, isLoading = false)
        showMix()
        open("Mix actions", "mix-menu-some")
        assertEquals("Save as Playlist, $only", entries()[1])
        compose.runOnIdle { mixDetail.value = MixDetailUi(mix, staged, isLoading = false) }
        compose.waitForIdle()
        compose.saveScreen("mix-menu-none")
        assertEquals("(Save as Playlist, $none)", entries()[1])
    }

    @Test
    fun anAlbumWithSongsThatMayLeaveSaysSoUnderAddToPlaylist() {
        detail.value = album.copy(tracks = fromMix)
        showContainer()
        open("Album actions", "album-menu-some")
        assertEquals("Add to Playlist, Only songs in your library", entries()[1])
        compose.runOnIdle { detail.value = album.copy(tracks = fromMix.take(1)) }
        compose.waitForIdle()
        assertEquals("(Add to Playlist, None of these songs are in your library yet)", entries()[1])
    }

    @Test
    fun aMixSaysWhyItCannotBeRefreshedOrSaved() {
        state.value = AppUiState(config = PersistedAppConfig(offlineOnly = true))
        showMix()
        open("Mix actions", "mix-menu-offline")
        assertEquals(listOf("(Refresh Mix, $OFFLINE)", "(Save as Playlist, $OFFLINE)"), entries())
    }

    @Test
    fun keptMusicWithNewSongsIsNotCompleteUntilTheyAreSaved() {
        fun saved(songs: Int) = AppUiState(offlineTrackIds = tracks.take(songs).map { it.id }.toSet())
        detail.value = album.copy(isPinned = true)
        state.value = saved(4)
        showContainer()
        compose.saveScreen("album-new-songs")
        named("Download the rest (4 of 6)").performClick()
        compose.runOnIdle {
            assertEquals("rest", done.last())
            state.value = saved(6)
        }
        named("Remove offline copy").assertIsEnabled()
    }

    @Test
    fun aCopyThatNeverGetsCompleteCanBeRemovedFromTheMenu() {
        fun incomplete(kept: ContainerDetailUi) = AppUiState(
            pinningTargets = mapOf(requireNotNull(kept.pinTarget) to PinDownloadProgress(0, 1, PinDownloadPhase.INCOMPLETE)),
            offlineTrackIds = tracks.drop(1).map { it.id }.toSet(),
        )
        detail.value = album.copy(isPinned = true)
        state.value = incomplete(detail.value)
        showContainer()
        named("Download the rest (5 of 6)").assertIsEnabled()
        open("Album actions", "album-menu-incomplete")
        assertEquals(
            listOf("Add to Queue", "Add to Playlist", "Share Album", "Editions", "Remove offline copy", "Delete Album"),
            entries(),
        )
        named("Remove offline copy").performClick()
        val artist = album.copy(
            kind = ContainerKind.ARTIST, pinTarget = FfiPinTarget.Artist("ar-1"), isPinned = true,
        )
        compose.runOnIdle {
            assertEquals("remove copy", done.last())
            detail.value = playlist.copy(isPinned = true)
            state.value = incomplete(detail.value)
        }
        open("Playlist actions")
        assertTrue("${entries()}", "Remove offline copy" in entries())
        named("Remove offline copy").performClick()
        compose.runOnIdle {
            detail.value = artist
            state.value = incomplete(artist)
        }
        open("Artist actions")
        assertEquals(listOf("Remove offline copy"), entries())
        // The menu stays as it is when the last song comes in.
        compose.runOnIdle { state.value = AppUiState(offlineTrackIds = tracks.map { it.id }.toSet()) }
        assertEquals(listOf("Remove offline copy"), entries())
        // The circle has these words too by now.
        compose.onNode(hasClickAction() and hasText("Remove offline copy")).performClick()
        compose.runOnIdle {
            assertEquals(3, done.count { it == "remove copy" })
            detail.value = artist.copy(isPinned = false)
        }
        named("Artist actions").assertDoesNotExist()
    }

    @Test
    fun aKeptPlaylistWithoutSongsIsNotComplete() {
        detail.value = playlist.copy(isPinned = true, tracks = emptyList())
        showContainer()
        named("Stop download (waiting)").assertIsEnabled()
    }

    @Test
    fun theButtonsStandBeforeTheSongsOfAnAlbumAndStayWhereTheyAre() {
        detail.value = album.copy(tracks = emptyList(), songCount = tracks.size, isLoading = true)
        showContainer()
        compose.saveScreen("album-loading")
        val names = listOf("Play", "Shuffle", "Keep offline", "Album actions")
        val before = names.map { named(it).assertIsNotEnabled().getUnclippedBoundsInRoot() }
        compose.runOnIdle { detail.value = album }
        assertEquals(before, names.map { named(it).assertIsEnabled().getUnclippedBoundsInRoot() })
    }

    @Test
    fun aPlaylistOfTheListenerCanBeEditedAndOneThatFillsItselfOnlyCopied() {
        detail.value = playlist
        showContainer()
        open("Playlist actions", "playlist-menu")
        val own = entries()
        assertEquals(3, own.size)
        assertEquals("Duplicate", own[1])
        assertEquals("Delete Playlist", own[2])
        named("Duplicate").performClick()
        compose.runOnIdle {
            assertEquals(listOf("duplicate"), done)
            detail.value = playlist.copy(id = "pl-2", kind = ContainerKind.SMART_PLAYLIST)
        }
        open("Playlist actions")
        assertEquals(listOf("Duplicate"), entries())
    }

    @Test
    fun anArtistHasNoMenu() {
        detail.value = album.copy(kind = ContainerKind.ARTIST, pinTarget = FfiPinTarget.Artist("ar-1"))
        showContainer()
        named("Album actions").assertDoesNotExist()
        named("Play").assertIsEnabled()
        named("Keep offline").assertIsEnabled()
    }

    @Test
    fun anAlbumOnItsWayToThePhoneShowsHowFarItIs() {
        showContainer()
        fun at(progress: PinDownloadProgress?, kept: Boolean, picture: String) {
            compose.runOnIdle {
                state.value = AppUiState(
                    pinningTargets = listOfNotNull(progress).associateBy { requireNotNull(album.pinTarget) },
                    offlineTrackIds = tracks.take(progress?.completed ?: 0).map { it.id }.toSet(),
                )
                detail.value = album.copy(isPinned = kept)
            }
            compose.saveScreen(picture)
        }
        at(PinDownloadProgress(0, 6, PinDownloadPhase.QUEUED), true, "album-waiting")
        at(PinDownloadProgress(3, 6, PinDownloadPhase.DOWNLOADING), true, "album-downloading")
        named("Stop download (3 of 6)").assertIsEnabled()
        at(PinDownloadProgress(3, 6, PinDownloadPhase.INCOMPLETE), true, "album-incomplete")
        named("Download the rest (3 of 6)").performClick()
        compose.runOnIdle { assertEquals("rest", done.last()) }
        compose.runOnIdle { state.value = AppUiState(offlineTrackIds = tracks.map { it.id }.toSet()) }
        compose.saveScreen("album-kept")
        named("Remove offline copy").assertIsEnabled()
    }

    private val mix = SoulbeetApiClient().parseContextualMix(
        JSONObject("""{"slug": "rainy_day", "kind": "weather", "custom_name": "Rainy Day", "track_count": 6}"""),
    )

    @Test
    fun dailyCoversShowTheirCategoryEvenWhenStoredAsMoments() {
        val daily = mutableStateOf(mix.copy(slug = "taste_island_core_2", kind = "moment"))
        show { DailyMixSleeveCard(mix = daily.value, onOpenDetail = {}, onPlayClick = {}) }
        compose.onNodeWithText("DAILY MIX", useUnmergedTree = true).assertExists()
        compose.runOnIdle { daily.value = daily.value.copy(slug = "taste_island_specialty_kids") }
        compose.onNodeWithText("SPECIALTY", useUnmergedTree = true).assertExists()
    }

    private val mixDetail = mutableStateOf(MixDetailUi(mix, tracks, isLoading = false))

    private fun showMix() = show {
        MixDetailSheet(
            detail = mixDetail.value, state = state.value, artAuthority = "test.art",
            onDismiss = {}, onPlayAll = {}, onShuffle = {}, onPlayIndex = {}, onSteer = {},
            onTogglePin = { _, _ -> }, onRefreshMix = { done += "refresh" },
            onSaveAsPlaylist = { name, _ -> done += "save $name" }, onAddToPlaylist = {},
            onShareTrack = {},
        )
    }

    private val decisions = SongDecisions { song, decision -> done += "$decision ${song.trackId}" }

    /** The first song waits for its season to end, the others are in the library. */
    private val fromMix = tracks.mapIndexed { nth, track -> track.copy(isDiscovery = nth == 0, isSeasonal = nth == 0) }

    private fun songMenu(nth: Int, picture: String? = null): List<String> {
        compose.onAllNodes(hasClickAction() and hasContentDescription("Track options"))[nth].performClick()
        compose.waitForIdle()
        picture?.let(compose::saveScreen)
        return entries()
    }

    @Test
    fun aSeasonalSongOfAMixIsAddedOrRemovedFromItsDots() {
        mixDetail.value = MixDetailUi(mix, fromMix, isLoading = false)
        showMix()
        assertEquals("it would leave a playlist again", listOf("Add to library", "Remove from mix"), songMenu(0, "mix-song-menu"))
        named("Add to library").performClick()
        assertEquals(listOf("Add to Playlist", "Share with Household"), songMenu(1))
        named("Add to Playlist").performClick()
        songMenu(0)
        named("Remove from mix").performClick()
        compose.runOnIdle { assertEquals(listOf("ADD_TO_LIBRARY s0", "REMOVE s0"), done) }
    }

    private fun seasonalWordsFit(language: String, font: Float) {
        RuntimeEnvironment.setFontScale(font)
        mixDetail.value = MixDetailUi(mix, fromMix, isLoading = false)
        showMix()
        fun said(word: Int) = RuntimeEnvironment.getApplication().getString(word)
        compose.onAllNodes(hasClickAction() and hasContentDescription(said(R.string.android_comp_track_options_cd)))[0].performClick()
        compose.waitForIdle()
        compose.saveScreen("mix-song-menu-$language-$font")
        for (word in listOf(R.string.player_add_to_library, R.string.player_remove_from_mix)) {
            val layout = layoutOf(compose.onNodeWithText(said(word), useUnmergedTree = true).fetchSemanticsNode())
            val lines = 0 until layout.lineCount
            assertTrue(said(word), !layout.didOverflowHeight && lines.all { layout.getLineRight(it) <= layout.size.width + 1f && !layout.isLineEllipsized(it) })
        }
        assertEquals(emptyList<String>(), compose.brokenWords())
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h740dp-xhdpi")
    fun theSeasonalMenuFitsInEnglish() = seasonalWordsFit("en", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "de-w360dp-h740dp-xhdpi")
    fun theSeasonalMenuFitsInGerman() = seasonalWordsFit("de", 1.3f)

    @Test
    @Config(sdk = [34], qualifiers = "de-w360dp-h740dp-xhdpi")
    fun theSeasonalMenuFitsInLargeGerman() = seasonalWordsFit("de", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "es-w360dp-h740dp-xhdpi")
    fun theSeasonalMenuFitsInSpanish() = seasonalWordsFit("es", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "fr-w360dp-h740dp-xhdpi")
    fun theSeasonalMenuFitsInFrench() = seasonalWordsFit("fr", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w360dp-h740dp-xhdpi")
    fun theSeasonalMenuFitsInRussian() = seasonalWordsFit("ru", 2f)

    @Test
    fun aSeasonalSongIsNeverRemovedFromTheLibrary() {
        detail.value = album.copy(tracks = fromMix)
        showContainer()
        val library = "Remove from library"
        // The menu goes with its row.
        fun closed(menu: List<String>) = menu.also {
            val shown = detail.value
            for (next in listOf(shown.copy(tracks = emptyList()), shown)) {
                compose.runOnIdle { detail.value = next }
                compose.waitForIdle()
            }
        }
        assertTrue(closed(songMenu(0)).let { "Add to library" in it && it.last() == "Remove from mix" && library !in it })
        assertTrue(closed(songMenu(1)).let { it.last() == library && "Remove from mix" !in it && "Add to library" !in it })
        compose.runOnIdle { detail.value = playlist.copy(tracks = fromMix, kind = ContainerKind.SMART_PLAYLIST) }
        assertTrue(closed(songMenu(0)).let { "Add to library" in it && it.last() == "Remove from mix" })
        assertTrue(closed(songMenu(1)).none { it.startsWith("Remove") })
        compose.runOnIdle { detail.value = playlist.copy(tracks = fromMix) }
        // As a sheet: it is too long for a menu beside its dots.
        compose.onAllNodes(hasClickAction() and hasContentDescription("Track options"))[0].performClick()
        for (entry in listOf("Remove from playlist", "Remove from mix", "Add to library")) named(entry).assertIsEnabled()
    }

    @Test
    fun theButtonsOfAMixStandBeforeItsSongsAndStayWhereTheyAre() {
        mixDetail.value = MixDetailUi(mix)
        showMix()
        val names = listOf("Play", "Shuffle", "Keep offline", "Mix actions")
        val before = names.map { named(it).getUnclippedBoundsInRoot() }
        compose.runOnIdle { mixDetail.value = MixDetailUi(mix, tracks, isLoading = false) }
        assertEquals(before, names.map { named(it).assertIsEnabled().getUnclippedBoundsInRoot() })
    }

    @Test
    fun aMixIsRefreshedAndSavedFromItsDotsWhichKeepTheirPlaceMeanwhile() {
        showMix()
        val dots = "Mix actions"
        open(dots, "mix-menu")
        assertEquals(listOf("Refresh Mix", "Save as Playlist"), entries())
        named("Refresh Mix").performClick()
        val before = named(dots).getUnclippedBoundsInRoot()
        compose.runOnIdle {
            assertEquals(listOf("refresh"), done)
            state.value = AppUiState(refreshingMixSlug = "rainy_day")
        }
        compose.saveScreen("mix-refreshing")
        named(dots).performClick()
        compose.onNodeWithText("Refresh Mix").assertDoesNotExist()
        assertEquals(before, named(dots).getUnclippedBoundsInRoot())

        compose.runOnIdle { state.value = AppUiState() }
        open(dots)
        compose.mainClock.autoAdvance = false
        named("Save as Playlist").performClick()
        compose.passFrames()
        pressInDialog("Create")
        assertEquals("save Rainy Day", done.last())
    }

    @Test
    fun theDeletionNamesTheAlbumAndOffersNothingWhileItIsChecked() {
        val asked = AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines")
        val deletion = mutableStateOf(asked)
        show {
            AlbumDeleteGuardSheet(
                deletion = deletion.value, oneStarMayDelete = false, onDismiss = { done += "cancel" }, onConfirm = { done += "delete" },
            )
        }
        compose.onNodeWithText("Night Garden · Hollow Pines").assertExists()
        assertEquals(0, compose.onAllNodes(hasClickAction() and hasText("Delete", substring = true)).fetchSemanticsNodes().size)
        compose.saveScreen("delete-checking")
        val cancel = named("Cancel").assertIsEnabled().getUnclippedBoundsInRoot()
        compose.runOnIdle {
            deletion.value = asked.copy(
                preview = AlbumDeleteGuardPreviewUi(
                    albumId = "al-1", albumName = "Night Garden", artist = "Hollow Pines", totalTracks = 6,
                    deletableTracks = 6, pendingDiscoveryTracks = 0, protectedTracks = 0, hardBlockedTracks = 0,
                    deletableBytes = 214_000_000L, otherListeners = emptyList(), ownPlaylists = emptyList(),
                    blockReasons = emptyList(),
                ),
            )
        }
        compose.saveScreen("delete-checked")
        assertEquals(cancel, named("Cancel").getUnclippedBoundsInRoot())
        compose.runOnIdle { assertTrue(done.isEmpty()) }
    }

    @Test
    fun editionsLoadFailAndArriveInOneSheet() {
        val found = AlbumEditionUi("r1", "Night Garden", "2016", "GB", "deluxe", 12, "CD")
        val shown = mutableStateOf(AlbumEditionsUi("al-1", "Night Garden", "Hollow Pines"))
        show {
            AlbumEditionsSheet(shown.value, onDismiss = {}, onPick = { done += it.id }, onRetry = { done += "retry" })
        }
        compose.saveScreen("editions-loading")
        val heading = compose.onNodeWithText("Editions").getUnclippedBoundsInRoot()
        compose.runOnIdle { shown.value = shown.value.copy(editions = emptyList(), failed = true) }
        compose.saveScreen("editions-failed")
        named("Retry").performClick()
        compose.runOnIdle { shown.value = shown.value.copy(failed = false) }
        compose.saveScreen("editions-none")
        named("Retry").assertDoesNotExist()
        compose.runOnIdle { shown.value = shown.value.copy(editions = listOf(found, found.copy(id = "r2", year = "2019"))) }
        compose.saveScreen("editions")
        assertEquals(heading, compose.onNodeWithText("Editions").getUnclippedBoundsInRoot())
        compose.onNode(hasClickAction() and hasText("2019", substring = true)).performClick()
        compose.runOnIdle { assertEquals(listOf("retry", "r2"), done) }
    }

    @Test
    fun editionsThatLookTheSameAreToldApartByDateAndBarcode() {
        val first = AlbumEditionUi("1", "Night Garden", "1997", "GB", null, 12, "CD", "1997-05-21", "0724")
        val editions = listOf(
            first,
            first.copy(id = "2", barcode = null),
            first.copy(id = "3", date = "1997-06", barcode = "0731"),
            first.copy(id = "4", format = "Cassette", barcode = "9"),
        )
        show {
            AlbumEditionsSheet(AlbumEditionsUi("al-1", "Night Garden", "Hollow Pines", editions), {}, {}, {})
        }
        compose.saveScreen("editions-alike")
        for (line in listOf(
            "May 21, 1997 · United Kingdom · CD · 12 tracks · Barcode 0724",
            "May 21, 1997 · United Kingdom · CD · 12 tracks",
            "Jun 1997 · United Kingdom · CD · 12 tracks",
            "1997 · United Kingdom · Cassette · 12 tracks",
        )) compose.onNodeWithText(line.dotted(), useUnmergedTree = true).assertExists()
    }

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theEditionsSheetKeepsItsPlaceWithLargeText() {
        RuntimeEnvironment.setFontScale(1.5f)
        val shown = mutableStateOf(AlbumEditionsUi("al-1", "Night Garden", "Hollow Pines"))
        show { AlbumEditionsSheet(shown.value, onDismiss = {}, onPick = {}, onRetry = {}) }
        fun heading() = compose.onNodeWithText("Издания").getUnclippedBoundsInRoot()
        val loading = heading()
        compose.runOnIdle { shown.value = shown.value.copy(editions = emptyList(), failed = true) }
        assertEquals("failed", loading, heading())
        compose.runOnIdle { shown.value = shown.value.copy(failed = false) }
        assertEquals("none", loading, heading())
        val found = AlbumEditionUi("r1", "Night Garden", "2016", "GB", null, 12, "CD")
        compose.runOnIdle { shown.value = shown.value.copy(editions = listOf(found)) }
        assertEquals("one edition", loading, heading())
    }

    /** The dot stands on the line of the word before it. */
    private fun String.dotted() = replace(" ·", "\u00A0·")
}
