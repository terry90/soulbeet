package org.soulbeet.app.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.SharedBatchUiState
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.SharedBatchSheet
import org.soulbeet.core.FfiShareBatchDetail
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class SharedBatchSheetTest {
    @get:Rule val compose = createComposeRule()

    private val song = FfiShareBatchTrack(
        "share-1", "Moth Lantern", "Hollow Pines", "Night Garden", 252u,
        "song-1", "album-1", null, FfiShareBatchTrackStatus.READY,
    )
    private val selected = mutableListOf<String?>()

    private fun showShare(tracks: List<FfiShareBatchTrack>, album: Boolean = false) {
        val detail = FfiShareBatchDetail(
            batchId = "batch", senderUsername = "Alex", recipientUsernames = emptyList(),
            isRecipient = true, createdAt = "2026-12-19T15:00:00Z", isAlbum = album,
            albumName = song.album, albumId = song.albumId, coverArtId = null,
            alreadyOwnedCount = 0u, indexingCount = 0u, tracks = tracks,
        )
        compose.setContent {
            SoulbeetTheme {
                SharedBatchSheet(
                    sharedState = SharedBatchUiState(isOpen = true, detail = detail),
                    artAuthority = "test.art",
                    notice = null,
                    onDismissNotice = {},
                    onDismiss = {},
                    onRefresh = {},
                    onPlayAll = { error("Unexpected playback") },
                    onPlayNextAll = { error("Unexpected queue change") },
                    onAddAllToQueue = { error("Unexpected queue change") },
                    onOpenAlbum = {},
                    playsSong = { false },
                    onPlayTrack = { error("Unexpected playback") },
                    onPlayTrackNext = { error("Unexpected queue change") },
                    onAddTrackToQueue = { error("Unexpected queue change") },
                    onAddToPlaylist = { selected += it.songId },
                )
            }
        }
        compose.waitForIdle()
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h400dp-xhdpi")
    fun singleShareHasADirectActionOnShortScreens() {
        RuntimeEnvironment.setFontScale(1.5f)
        showShare(listOf(song))
        val playNext = compose.onNodeWithText("Als Nächstes").getUnclippedBoundsInRoot()
        val queue = compose.onNodeWithText("Zur Warteschlange").getUnclippedBoundsInRoot()
        assertTrue("Long labels need separate rows", playNext.bottom <= queue.top)
        val action = compose.onNodeWithText("Zur Playlist hinzufügen").performScrollTo().assertIsDisplayed()
        assertEquals(action.getUnclippedBoundsInRoot(), action.getBoundsInRoot())
        action.performTouchInput { click() }
        assertEquals(listOf("song-1"), selected)
    }

    @Test
    fun albumOffersTheActionOnlyInAReadySongsMenu() {
        val removed = song.copy(shareId = "share-2", title = "Cold Frame", status = FfiShareBatchTrackStatus.REMOVED)
        showShare(listOf(removed, song), album = true)
        compose.onNodeWithText("Add to Playlist").assertDoesNotExist()
        compose.onNodeWithContentDescription("More options for Cold Frame").assertDoesNotExist()
        compose.onNodeWithContentDescription("More options for Moth Lantern").performClick()
        compose.onNodeWithText("Add to Playlist").performClick()
        assertEquals(listOf("song-1"), selected)
    }
}
