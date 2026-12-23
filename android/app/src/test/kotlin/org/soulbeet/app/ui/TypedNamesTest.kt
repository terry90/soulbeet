package org.soulbeet.app.ui

import android.provider.Settings
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.LocalSaveableStateRegistry
import androidx.compose.runtime.saveable.SaveableStateRegistry
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.MixDetailUi
import org.soulbeet.app.PlaylistAddition
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.queueTrack
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.AddToPlaylistSheet
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.app.ui.screens.MixDetailSheet

/** A name that was typed comes back where it was typed, and shows for nothing and nobody else. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class TypedNamesTest {
    @get:Rule val compose = createComposeRule()

    /** The page that is shown, with what an earlier one left behind. */
    private val shown = mutableStateOf<Pair<@Composable () -> Unit, SaveableStateRegistry>?>(null)

    @Before
    fun setUp() {
        val app = RuntimeEnvironment.getApplication()
        Settings.Global.putFloat(app.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f)
    }

    private fun show(page: @Composable () -> Unit, left: Map<String, List<Any?>>) {
        compose.runOnIdle { shown.value = null }
        compose.runOnIdle { shown.value = page to SaveableStateRegistry(left) { true } }
        compose.waitForIdle()
    }

    private fun press(name: String) {
        compose.onAllNodes(hasClickAction() and (hasText(name) or hasContentDescription(name))).onLast()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
    }

    /** Types into the form that [open] brings up on the [first] of the pages, then shows each of them again. */
    private fun assertKeptForTheFirst(pages: List<@Composable () -> Unit>, open: () -> Unit) {
        compose.setContent {
            shown.value?.let { (page, registry) ->
                CompositionLocalProvider(LocalSaveableStateRegistry provides registry) { SoulbeetTheme { page() } }
            }
        }
        show(pages.first(), emptyMap())
        open()
        compose.onAllNodes(hasSetTextAction()).onFirst().performTextReplacement(TYPED)
        val left = compose.runOnIdle { shown.value!!.second.performSave() }
        pages.forEachIndexed { nth, page ->
            show(page, left)
            val again = if (nth == 0) 1 else 0
            compose.onAllNodes(hasSetTextAction()).assertCountEquals(2 * again)
            compose.onAllNodes(hasText(TYPED)).assertCountEquals(again)
            if (nth == 0) return@forEachIndexed
            open()
            compose.onAllNodes(hasSetTextAction()).assertCountEquals(2)
            compose.onAllNodes(hasText(TYPED)).assertCountEquals(0)
        }
        assertEquals(true, pages.size > 1)
    }

    private fun picker(song: String, account: String): @Composable () -> Unit = {
        AddToPlaylistSheet(
            songs = PlaylistAddition("Moth Lantern", "Hollow Pines", listOf(song)), account = account, playlists = emptyList(),
            artAuthority = "test.art", isBusy = false, onDismiss = {}, onSelectPlaylist = {},
            onCreatePlaylistWithTrack = { _, _ -> },
        )
    }

    @Test
    fun theNewPlaylistOfASong() =
        assertKeptForTheFirst(listOf(picker("s1", "ann"), picker("s2", "ann"), picker("s1", "bob"))) { press("New Playlist") }

    private fun AppUiState.of(account: String) = copy(config = config.copy(username = account))

    private fun library(account: String): @Composable () -> Unit = {
        LibraryScreen(
            state = AppUiState(
                isBooting = false, hasLoadedLibrarySnapshot = true, libraryCategory = LibraryCategory.PLAYLISTS,
            ).of(account),
            artAuthority = "test.art", bottomContentPadding = PaddingValues(), onToggleOfflineOnly = {}, onSelectCategory = {},
            onOpenPlaylist = {}, onOpenAlbum = {}, onOpenArtist = {}, onTogglePin = { _, _ -> }, onPlayQueue = { _, _, _ -> },
            onPlayTriageCard = {}, onStarTrack = {}, onRemoveTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
            onCreatePlaylist = { _, _ -> }, onKeepDiscovery = {}, onDropDiscovery = {}, onLibraryTrackQueryChange = {},
            onSelectLibraryTrackSort = {}, onToggleLibraryTrackSortOrder = {}, onLoadMoreLibraryTracks = {},
            onRetryLibraryTracks = {}, onPlayAllLibraryTracks = {}, onPlayShuffledLibraryTracks = {},
        )
    }

    @Test
    fun theNewPlaylistOfTheLibrary() = assertKeptForTheFirst(listOf(library("ann"), library("bob"))) { press("New Playlist") }

    private fun mix(slug: String, account: String): @Composable () -> Unit = {
        val mix = ContextualMixUi(
            slug = slug, kind = "moment", i18nKey = "", title = slug, subtitle = "", countryCode = null, localPct = null,
            ownedPct = 90, offlinePriority = false, excludeFromCoreTaste = false, steering = CultureSteeringOption.BALANCED,
            activeFrom = null, activeUntil = null, expiresAt = null, navidromePlaylistId = null, trackCount = 1, targetTracks = 1,
        )
        MixDetailSheet(
            detail = MixDetailUi(mix, listOf(queueTrack("Song")), isLoading = false), state = AppUiState().of(account),
            artAuthority = "test.art", onDismiss = {}, onPlayAll = {}, onShuffle = {}, onPlayIndex = {}, onSteer = {},
            onTogglePin = { _, _ -> }, onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
        )
    }

    @Test
    fun theCopyOfAMix() = assertKeptForTheFirst(listOf(mix("focus", "ann"), mix("late_night", "ann"), mix("focus", "bob"))) {
        press("Mix actions")
        press("Save as Playlist")
    }

    private fun playlist(id: String): @Composable () -> Unit = {
        ContainerDetailSheet(
            detail = ContainerDetailUi(
                id = id, kind = ContainerKind.USER_PLAYLIST, title = id, subtitle = "", coverArtId = null, pinTarget = null,
                isPinned = false, tracks = listOf(queueTrack("Song")),
            ),
            state = AppUiState(), artAuthority = "test.art", onDismiss = {}, onPlayAll = {}, onShuffleAll = {}, onPlayIndex = {},
            onTogglePin = {}, onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {}, onShareAlbum = {},
            onRemoveFromPlaylist = {}, onRemoveFromLibrary = {}, onRenamePlaylist = { _, _ -> }, onDeletePlaylist = { false },
        )
    }

    @Test
    fun theNewNameOfAPlaylist() = assertKeptForTheFirst(listOf(playlist("Road trip"), playlist("Rain"))) {
        press("Playlist actions")
        press("Rename / Edit")
    }

    private companion object {
        const val TYPED = "Surprise for Anna"
    }
}
