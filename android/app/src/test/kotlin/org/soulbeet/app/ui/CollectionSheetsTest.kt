package org.soulbeet.app.ui

import android.os.Looper
import android.provider.Settings
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getAllSemanticsNodes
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
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.core.view.children
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDeletionUi
import org.soulbeet.app.AlbumEditionsUi
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.MixDetailUi
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.AlbumEditionUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.AlbumDeleteGuardSheet
import org.soulbeet.app.ui.screens.AlbumEditionsSheet
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.app.ui.screens.MixDetailSheet
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.media.PinDownloadPhase
import java.time.Duration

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
        compose.setContent { SoulbeetTheme { content() } }
        compose.focusSheet()
    }

    private fun showContainer() = show {
        ContainerDetailSheet(
            detail = detail.value, state = state.value, artAuthority = "test.art", onDismiss = {},
            onPlayAll = { done += "play" }, onShuffleAll = { done += "shuffle" }, onPlayIndex = {},
            onTogglePin = { done += "keep" }, onKeepOffline = { done += "rest" }, onStarTrack = {},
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

    /** The text fields of a dialog never rest under Robolectric, so this does not wait for them. */
    private fun pressInDialog(word: String) {
        fun roots(view: View): List<ViewRootForTest> = when (view) {
            is ViewRootForTest -> listOf(view)
            is ViewGroup -> view.children.toList().flatMap(::roots)
            else -> emptyList()
        }
        WindowInspector.getGlobalWindowViews().flatMap(::roots)
            .flatMap { it.semanticsOwner.getAllSemanticsNodes(mergingEnabled = true) }
            .first { node -> node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == word } == true }
            .config[SemanticsActions.OnClick].action!!.invoke()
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
            listOf("Add to Queue", "Add to Playlist", "(Share Album)", "(Editions)", "(Delete Album)"), entries(),
        )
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
        at(null, true, "album-kept")
        named("Remove offline copy").assertIsEnabled()
    }

    private val mix = SoulbeetApiClient().parseContextualMix(
        JSONObject("""{"slug": "rainy_day", "kind": "weather", "custom_name": "Rainy Day", "track_count": 6}"""),
    )

    private val mixDetail = mutableStateOf(MixDetailUi(mix, tracks, isLoading = false))

    private fun showMix() = show {
        MixDetailSheet(
            detail = mixDetail.value, state = state.value, artAuthority = "test.art",
            onDismiss = {}, onPlayAll = {}, onShuffle = {}, onPlayIndex = {}, onSteer = {},
            onTogglePin = { _, _ -> }, onRefreshMix = { done += "refresh" },
            onSaveAsPlaylist = { name, _ -> done += "save $name" }, onStarTrack = {}, onAddToPlaylist = {},
            onShareTrack = {},
        )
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
        repeat(5) {
            compose.mainClock.advanceTimeByFrame()
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
        }
        pressInDialog("Create")
        assertEquals("save Rainy Day", done.last())
    }

    @Test
    fun theDeletionNamesTheAlbumAndOffersNothingWhileItIsChecked() {
        val asked = AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines")
        val deletion = mutableStateOf(asked)
        show {
            AlbumDeleteGuardSheet(
                deletion = deletion.value, oneStarMayDelete = false, busy = false, onDismiss = { done += "cancel" }, onConfirm = { done += "delete" },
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
}
