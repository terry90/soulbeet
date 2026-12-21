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
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import org.junit.Assert.assertEquals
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
import org.soulbeet.app.ui.components.NoticePosition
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
        compose.focusSheet()
    }

    private fun tapLastPlaylist() {
        val last = playlists.value.last()
        val row = compose.onNodeWithText(last.name).assertIsDisplayed()
        val bounds = row.getBoundsInRoot()
        assertEquals(row.getUnclippedBoundsInRoot(), bounds)
        notice.value?.let {
            compose.onNodeWithText(it.message).assertIsDisplayed()
            compose.assertNoticeAbove(row, it.isError)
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
    fun confirmationStaysBelowTheCutoutAsTheSheetOpens() {
        val window = IntSize(780, 1688)
        val message = IntSize(360, 124)
        val position = NoticePosition(topInset = 90)
        for (top in listOf(1600, 900, 480, 90)) {
            val anchor = IntRect(0, top, window.width, window.height)
            assertEquals(
                IntOffset(210, 90),
                position.calculatePosition(anchor, window, LayoutDirection.Ltr, message),
            )
        }
    }

    @Test
    fun aNoticeCannotMoveTheLastRowWhileThePickerIsOpen() {
        RuntimeEnvironment.setFontScale(1.5f)
        loadPlaylists(24)
        showPicker()
        val name = playlists.value.last().name
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(name))
        val row = compose.onNodeWithText(name)
        val before = row.getBoundsInRoot()
        val message = "Could not connect to the music server. ".repeat(4).trim()
        compose.runOnIdle { notice.value = UiNotice(message, isError = true) }
        val banner = compose.onNodeWithText(message).assertIsDisplayed()
        assertEquals(before, row.getBoundsInRoot())
        banner.performTouchInput { click() }
        banner.assertDoesNotExist()
        assertEquals(before, row.getBoundsInRoot())
        tapLastPlaylist()
    }

    @Test
    fun queueConfirmationCannotCoverTheLastPlaylistEvenAtTheEndOfALongList() {
        loadPlaylists(24)
        notice.value = UiNotice("Added to queue", isConfirmation = true)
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
