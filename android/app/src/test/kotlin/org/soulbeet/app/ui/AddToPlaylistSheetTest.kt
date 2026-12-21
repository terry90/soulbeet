package org.soulbeet.app.ui

import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.UiNotice
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.AddToPlaylistSheet
import org.soulbeet.core.FfiPlaylist

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class AddToPlaylistSheetTest {
    @get:Rule val compose = createComposeRule()

    private val notice = mutableStateOf<UiNotice?>(null)
    private val playlists = mutableStateOf(emptyList<FfiPlaylist>())
    private val selected = mutableListOf<String>()

    private fun loadPlaylists(count: Int) {
        playlists.value = List(count) { index ->
            FfiPlaylist(
                id = "pl-$index", name = "Playlist $index", kind = "user", slug = null,
                comment = null, owner = "me", songCount = 3L, durationSecs = 550L,
                coverArtId = null, isSmart = false, changedAt = null, offlinePriority = false, updatedAt = 0L,
            )
        }
    }

    private fun showPicker() {
        val track = buildFallbackFfiTrack("song-1", "Moth Lantern", "Hollow Pines", "Night Garden", null, 252000uL)
        compose.setContent {
            SoulbeetTheme {
                AddToPlaylistSheet(
                    track = track,
                    playlists = playlists.value,
                    artAuthority = "test.art",
                    isBusy = false,
                    onDismiss = {},
                    onSelectPlaylist = { selected += it.id },
                    onCreatePlaylistWithTrack = { _, _ -> },
                    notice = notice.value,
                    onDismissNotice = { notice.value = null },
                )
            }
        }
        compose.waitForIdle()
    }

    private fun tapLastPlaylist() {
        val last = playlists.value.last()
        val row = compose.onNodeWithText(last.name).assertIsDisplayed()
        val bounds = row.getBoundsInRoot()
        assertEquals(row.getUnclippedBoundsInRoot(), bounds)
        notice.value?.let {
            val banner = compose.onNodeWithText(it.message).assertIsDisplayed().getBoundsInRoot()
            assertFalse("Notice $banner covers last row $bounds", banner.top < bounds.bottom && bounds.top < banner.bottom)
        }
        row.performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf(last.id), selected) }
    }

    @Test
    fun sixPlaylistsFitOnATallPhoneWhenTheLibraryArrives() {
        showPicker()
        compose.runOnIdle { loadPlaylists(6) }
        tapLastPlaylist()
    }

    @Test
    fun largeTextShowsTheWholeSixthPlaylistWithoutASwipe() {
        RuntimeEnvironment.setFontScale(1.5f)
        loadPlaylists(6)
        showPicker()
        tapLastPlaylist()
    }

    @Test
    fun swipeFromTheBottomReachesTheLastRowWithoutANotice() {
        loadPlaylists(16)
        showPicker()
        val list = compose.onNode(hasScrollToIndexAction())
        repeat(2) { list.performTouchInput { swipeUp() } }
        tapLastPlaylist()
    }

    @Test
    fun queueConfirmationCannotCoverTheLastPlaylistEvenAtTheEndOfALongList() {
        loadPlaylists(24)
        notice.value = UiNotice("Added \"Moth Lantern\" to queue")
        showPicker()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Playlist 23"))
        tapLastPlaylist()
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w560dp-h272dp-xhdpi")
    fun lastPlaylistRemainsReachableWithLargeTextAndAnErrorInLandscape() {
        RuntimeEnvironment.setFontScale(1.5f)
        loadPlaylists(12)
        notice.value = UiNotice("Verbindung zum Server unterbrochen. Versuche es erneut.", isError = true)
        showPicker()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Playlist 11"))
        tapLastPlaylist()
    }
}
